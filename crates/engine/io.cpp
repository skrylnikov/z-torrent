#include <arpa/inet.h>
#include <fcntl.h>
#include <netinet/tcp.h>
#include <sys/socket.h>
#include <unistd.h>

#include <rtc/rtc.hpp>

#include <algorithm>
#include <cerrno>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <deque>
#include <memory>
#include <mutex>

namespace {
using namespace std::chrono_literals;
using Channel = std::shared_ptr<rtc::DataChannel>;

struct Inbox {
    std::mutex mutex;
    std::condition_variable changed;
    std::deque<rtc::binary> queue;
    size_t bytes = 0, offset = 0;
    bool closed = false, gathered = false, writable = false;
    Channel channel;
    int wake = -1;
    bool armed = false;

    ~Inbox() {
        if (wake >= 0)
            ::close(wake);
    }

    bool watch(int fd) {
        if (fd < 0)
            return true;
        wake = fcntl(fd, F_DUPFD_CLOEXEC, 0);
        return wake >= 0;
    }

    // The session has one I/O owner. Arm under the same lock as the state
    // check so a callback between checking and polling cannot be lost.
    template <class Ready>
    bool wait(std::unique_lock<std::mutex> &lock, std::chrono::seconds limit, Ready ready) {
        if (wake < 0)
            return changed.wait_for(lock, limit, ready);
        if (ready())
            return true;
        armed = true;
        return false;
    }

    void notify() {
        if (wake < 0) {
            changed.notify_all();
        } else if (armed) {
            armed = false;
            while (::send(wake, "!", 1, MSG_DONTWAIT | MSG_NOSIGNAL) < 0 && errno == EINTR) {}
        }
    }

    void signal(bool &flag) {
        std::lock_guard lock(mutex);
        flag = true;
        notify();
    }
};

struct Connection {
    int fd = -1;
    std::shared_ptr<Inbox> inbox;
    std::shared_ptr<rtc::PeerConnection> pc;
    std::shared_ptr<rtc::WebSocket> ws;

    ~Connection() {
        if (fd >= 0)
            ::close(fd);
        if (pc)
            pc->close();
        if (ws)
            ws->close();
    }
};

Connection *connection(uint64_t h) { return reinterpret_cast<Connection *>(h); }

uint64_t socket_handle(int fd) {
    if (fd < 0)
        return 0;
    auto c = new (std::nothrow) Connection;
    if (!c) {
        ::close(fd);
        return 0;
    }
    c->fd = fd;
    timeval timeout{30, 0};
    int enabled = 1;
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout));
    setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &enabled, sizeof(enabled));
#ifdef SO_NOSIGPIPE
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &enabled, sizeof(enabled));
#endif
    return reinterpret_cast<uint64_t>(c);
}

void attach(std::weak_ptr<Inbox> weak, Channel channel) {
    auto q = weak.lock();
    if (!q)
        return;
    {
        std::lock_guard lock(q->mutex);
        if (q->channel)
            return;
        q->channel = channel;
    }
    channel->onError([weak](const std::string &) {
        if (auto q = weak.lock())
            q->signal(q->closed);
    });
    channel->onClosed([weak] {
        if (auto q = weak.lock())
            q->signal(q->closed);
    });
    channel->onOpen([weak] {
        if (auto q = weak.lock())
            q->signal(q->writable);
    });
    channel->setBufferedAmountLowThreshold(256 * 1024);
    channel->onBufferedAmountLow([weak] {
        if (auto q = weak.lock())
            q->signal(q->writable);
    });
    channel->onMessage([weak](rtc::message_variant message) {
        auto q = weak.lock();
        if (!q)
            return;
        auto data = std::get_if<rtc::binary>(&message);
        std::lock_guard lock(q->mutex);
        if (q->closed)
            return;
        if (!data || data->empty() || data->size() > 4194304 - q->bytes ||
            q->queue.size() >= 4096) {
            q->closed = true;
        } else {
            q->bytes += data->size();
            q->queue.emplace_back(std::move(*data));
        }
        q->notify();
    });
    if (channel->isOpen())
        q->signal(q->writable);
}
} // namespace

extern "C" uint64_t zt_io_tcp(const uint8_t *ip, size_t n, uint16_t port, int listen_mode) {
    sockaddr_in addr{};
    char host[INET_ADDRSTRLEN]{};
    if (!n || n >= sizeof(host) || memchr(ip, 0, n))
        return 0;
    memcpy(host, ip, n);
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port);
    if (inet_pton(AF_INET, host, &addr.sin_addr) != 1)
        return 0;
    auto h = socket_handle(socket(AF_INET, SOCK_STREAM, 0));
    if (!h)
        return 0;
    int fd = connection(h)->fd;
    auto sa = reinterpret_cast<sockaddr *>(&addr);
    if (listen_mode ? (bind(fd, sa, sizeof(addr)) || listen(fd, 16))
                    : connect(fd, sa, sizeof(addr))) {
        delete connection(h);
        return 0;
    }
    return h;
}

extern "C" uint16_t zt_io_port(uint64_t h) {
    sockaddr_in addr{};
    socklen_t len = sizeof(addr);
    if (!h || getsockname(connection(h)->fd, reinterpret_cast<sockaddr *>(&addr), &len))
        return 0;
    return ntohs(addr.sin_port);
}

extern "C" uint64_t zt_io_accept(uint64_t h) {
    return h ? socket_handle(accept(connection(h)->fd, nullptr, nullptr)) : 0;
}

static rtc::Configuration ice_config(const char *urls) {
    rtc::Configuration config;
    while (*urls) {
        config.iceServers.emplace_back(urls);
        urls += strlen(urls) + 1;
    }
    return config;
}

extern "C" int zt_io_ice_valid(const char *urls) try {
    ice_config(urls);
    return 1;
} catch (...) {
    return 0;
}

extern "C" uint64_t zt_io_rtc_async(int initiator, const char *urls, int fd) try {
    auto c = std::make_unique<Connection>();
    c->inbox = std::make_shared<Inbox>();
    std::weak_ptr<Inbox> weak = c->inbox;
    if (!c->inbox->watch(fd))
        return 0;
    c->pc = std::make_shared<rtc::PeerConnection>(ice_config(urls));
    c->pc->onGatheringStateChange([weak](rtc::PeerConnection::GatheringState state) {
        if (state == rtc::PeerConnection::GatheringState::Complete)
            if (auto q = weak.lock())
                q->signal(q->gathered);
    });
    c->pc->onStateChange([weak](rtc::PeerConnection::State state) {
        if (state == rtc::PeerConnection::State::Failed ||
            state == rtc::PeerConnection::State::Closed)
            if (auto q = weak.lock())
                q->signal(q->closed);
    });
    if (initiator)
        attach(weak, c->pc->createDataChannel("ztorrent"));
    else
        c->pc->onDataChannel([weak](Channel dc) { attach(weak, dc); });
    return reinterpret_cast<uint64_t>(c.release());
} catch (...) {
    return 0;
}

extern "C" uint64_t zt_io_rtc(int initiator) {
    return zt_io_rtc_async(initiator, "", -1);
}

extern "C" int zt_io_ready(uint64_t h) try {
    auto &q = *connection(h)->inbox;
    std::unique_lock lock(q.mutex);
    if (!q.wait(lock, 15s, [&] { return q.writable || q.closed; }))
        return q.wake >= 0 ? -4 : -2;
    return q.closed ? -2 : 0;
} catch (...) {
    return -2;
}

extern "C" int zt_io_candidate(uint64_t h, const uint8_t *line, size_t n) try {
    connection(h)->pc->addRemoteCandidate(rtc::Candidate(
        std::string(reinterpret_cast<const char *>(line), n)));
    return 0;
} catch (...) {
    return -3;
}

extern "C" int zt_io_remote(uint64_t h, const uint8_t *sdp, size_t n, int offer) try {
    if (!h || !connection(h)->pc || !n || n > 65536 || memchr(sdp, 0, n))
        return -1;
    std::string text(reinterpret_cast<const char *>(sdp), n);
    connection(h)->pc->setRemoteDescription(rtc::Description(text, offer ? "offer" : "answer"));
    return 0;
} catch (...) {
    return -3;
}

extern "C" int zt_io_local(uint64_t h, uint8_t *out, size_t n) try {
    if (!h || !connection(h)->pc)
        return -1;
    auto &q = *connection(h)->inbox;
    std::unique_lock lock(q.mutex);
    if (!q.wait(lock, 15s, [&] { return q.gathered || q.closed; }))
        return q.wake >= 0 ? -4 : -2;
    if (q.closed)
        return -2;
    lock.unlock();
    auto desc = connection(h)->pc->localDescription();
    if (!desc)
        return -2;
    std::string text = *desc;
    if (text.size() > n || text.size() > 65536)
        return -1;
    memcpy(out, text.data(), text.size());
    return static_cast<int>(text.size());
} catch (...) {
    return -2;
}

static int send_bytes(uint64_t h, const uint8_t *data, size_t n, bool once) try {
    auto &c = *connection(h);
    while (n) {
        size_t sent;
        if (c.fd >= 0) {
            auto rc = send(c.fd, data, n, MSG_NOSIGNAL);
            if (rc < 0 && errno == EINTR)
                continue;
            if (rc <= 0)
                return -2;
            sent = rc;
        } else {
            auto &q = *c.inbox;
            std::unique_lock lock(q.mutex);
            if (!q.wait(lock, 30s, [&] { return q.writable || q.closed; }))
                return q.wake >= 0 ? -4 : -2;
            if (q.closed)
                return -2;
            auto dc = q.channel;
            lock.unlock();
            sent = std::min(n, size_t(65536));
            if (const auto limit = dc->maxMessageSize())
                sent = std::min(sent, limit);
            dc->send(reinterpret_cast<const std::byte *>(data), sent);
            if (dc->bufferedAmount() > 524288) {
                lock.lock();
                q.writable = dc->bufferedAmount() <= 262144;
            }
        }
        if (once)
            return static_cast<int>(sent);
        data += sent;
        n -= sent;
    }
    return 0;
} catch (...) {
    return -2;
}

extern "C" int zt_io_send(uint64_t h, const uint8_t *data, size_t n) {
    return send_bytes(h, data, n, false);
}

extern "C" int zt_io_send_some(uint64_t h, const uint8_t *data, size_t n) {
    return send_bytes(h, data, n, true);
}

static ssize_t read_bytes(uint64_t h, uint8_t *out, size_t n, bool exact) try {
    auto &c = *connection(h);
    size_t at = 0;
    while (at < n) {
        if (c.fd >= 0) {
            auto rc = recv(c.fd, out + at, n - at, 0);
            if (rc < 0 && errno == EINTR)
                continue;
            if (rc <= 0)
                return rc == 0 && !at ? 0 : -2;
            at += rc;
        } else {
            auto &q = *c.inbox;
            std::unique_lock lock(q.mutex);
            if (!q.wait(lock, 30s, [&] { return !q.queue.empty() || q.closed; }))
                return q.wake >= 0 ? -4 : -2;
            if (q.queue.empty())
                return at ? -2 : 0;
            auto &front = q.queue.front();
            size_t take = std::min(n - at, front.size() - q.offset);
            memcpy(out + at, front.data() + q.offset, take);
            at += take;
            q.bytes -= take;
            q.offset += take;
            if (q.offset == front.size()) {
                q.queue.pop_front();
                q.offset = 0;
            }
        }
        if (!exact && at)
            return static_cast<ssize_t>(at);
    }
    return exact ? 1 : 0;
} catch (...) {
    return -2;
}

extern "C" int zt_io_read(uint64_t h, uint8_t *out, size_t n) {
    return static_cast<int>(read_bytes(h, out, n, true));
}

extern "C" ssize_t zt_io_read_some(uint64_t h, uint8_t *out, size_t n) {
    return read_bytes(h, out, n, false);
}

extern "C" void zt_io_close(uint64_t h) { delete connection(h); }

extern "C" uint64_t zt_io_ws_async(const uint8_t *url, size_t n, int fd) try {
    if (!n || n > 4096 || memchr(url, 0, n))
        return 0;
    auto c = std::make_unique<Connection>();
    c->inbox = std::make_shared<Inbox>();
    std::weak_ptr<Inbox> weak = c->inbox;
    if (!c->inbox->watch(fd))
        return 0;
    rtc::WebSocketConfiguration config;
    config.maxMessageSize = 65536;
    if (fd >= 0) {
        config.pingInterval = 30s;
        config.maxOutstandingPings = 2;
    }
    c->ws = std::make_shared<rtc::WebSocket>(config);
    c->ws->onError([weak](const std::string &) {
        if (auto q = weak.lock())
            q->signal(q->closed);
    });
    c->ws->onClosed([weak] {
        if (auto q = weak.lock())
            q->signal(q->closed);
    });
    c->ws->onOpen([weak] {
        if (auto q = weak.lock())
            q->signal(q->writable);
    });
    c->ws->onMessage([weak](rtc::message_variant message) {
        auto q = weak.lock();
        if (!q)
            return;
        auto text = std::get_if<std::string>(&message);
        std::lock_guard lock(q->mutex);
        if (!text || text->empty() || text->size() > 65536 || q->queue.size() >= 16) {
            q->closed = true;
        } else {
            auto start = reinterpret_cast<const std::byte *>(text->data());
            q->queue.emplace_back(start, start + text->size());
        }
        q->notify();
    });
    c->ws->open(std::string(reinterpret_cast<const char *>(url), n));
    if (fd < 0 && zt_io_ready(reinterpret_cast<uint64_t>(c.get())) != 0)
        return 0;
    return reinterpret_cast<uint64_t>(c.release());
} catch (...) {
    return 0;
}

extern "C" uint64_t zt_io_ws(const uint8_t *url, size_t n) {
    return zt_io_ws_async(url, n, -1);
}

extern "C" int zt_io_ws_send(uint64_t h, const uint8_t *text, size_t n) try {
    connection(h)->ws->send(std::string(reinterpret_cast<const char *>(text), n));
    return 0;
} catch (...) {
    return -2;
}

extern "C" int zt_io_ws_read(uint64_t h, uint8_t *out, size_t n) try {
    auto &q = *connection(h)->inbox;
    std::unique_lock lock(q.mutex);
    if (!q.wait(lock, 15s, [&] { return !q.queue.empty() || q.closed; }))
        return q.wake >= 0 ? -4 : -2;
    if (q.queue.empty())
        return -2;
    auto &msg = q.queue.front();
    if (msg.size() > n)
        return -1;
    int size = static_cast<int>(msg.size());
    memcpy(out, msg.data(), msg.size());
    q.queue.pop_front();
    return size;
} catch (...) {
    return -2;
}
