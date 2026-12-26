// Benchmark-only host for Rakshasa libTorrent 0.16.31. One session per process.
#include <arpa/inet.h>
#include <sys/resource.h>
#include <unistd.h>
#include <chrono>
#include <csignal>
#include <fstream>
#include <iostream>
#include <memory>
#include <thread>

#include <torrent/torrent.h>
#include <torrent/throttle.h>
#include <torrent/data/download_data.h>
#include <torrent/data/file_list.h>
#include <torrent/exceptions.h>
#include <torrent/object.h>
#include <torrent/object_stream.h>
#include <torrent/runtime/download_manager.h>
#include <torrent/runtime/network_config.h>
#include <torrent/runtime/network_manager.h>
#include <torrent/system/callbacks.h>
#include <torrent/system/scheduler.h>
#include <torrent/system/thread.h>

using namespace std::chrono_literals;
namespace rt = torrent::runtime;

static double cpu() {
    timespec t{};
    clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

int main(int argc, char **argv) try {
    if (argc != 4 && argc != 5)
        return 2;
    const auto port = std::stoi(argv[3]);
    const bool seed = port == 0;
    std::signal(SIGPIPE, SIG_IGN);
    srandom(getpid());
    srand48(getpid());
    rlimit limit{};
    if (!getrlimit(RLIMIT_NOFILE, &limit) && limit.rlim_cur < 1024 && limit.rlim_max >= 1024) {
        limit.rlim_cur = 1024;
        setrlimit(RLIMIT_NOFILE, &limit);
    }
    torrent::initialize_main_thread();
    torrent::initialize();
    rt::network_config()->set_block_ipv6(true);
    rt::network_config()->set_bind_inet_address("127.0.0.1");
    rt::initialize_network();
    if (argc == 5)
        torrent::down_throttle_global()->set_max_rate(std::stoull(argv[4]));
    auto metadata = std::make_unique<torrent::Object>();
    std::ifstream input(argv[1], std::ios::binary);
    if (!(input >> *metadata))
        throw std::runtime_error("invalid metainfo");
    auto d = rt::download_manager()->add_new(std::move(metadata), 0);
    d.file_list()->set_root_dir(argv[2]);
    d.open();
    const auto check_start = std::chrono::steady_clock::now();
    const auto check_cpu = cpu();
    d.hash_check(false);

    std::thread stop;
    double initial = 0;
    std::chrono::steady_clock::time_point begin;
    torrent::system::SchedulerEntry tick;
    uint64_t last_progress = 0;
    tick.slot() = [&] {
        if (begin != std::chrono::steady_clock::time_point{}) {
            if (d.bytes_done() == last_progress)
                throw std::runtime_error("No download progress for 20 seconds at " +
                                         std::to_string(last_progress) + " bytes");
            last_progress = d.bytes_done();
            torrent::this_thread::scheduler()->wait_for(&tick, 20s);
            return;
        }
        if (d.is_hash_checked()) {
            if (seed != d.file_list()->is_done())
                throw std::runtime_error("unexpected initial state");
            d.start(rt::download_start_skip_tracker);
            initial = cpu();
            if (seed) {
                const auto check_time = std::chrono::steady_clock::now() - check_start;
                std::cout << rt::listen_port() << " "
                          << std::chrono::duration<double>(check_time).count() << " "
                          << initial - check_cpu << std::endl;
                stop = std::thread([] {
                    std::cin.get();
                    torrent::main_thread::callback([] { throw torrent::shutdown_exception(); });
                });
                return;
            }
            sockaddr_in address{};
            address.sin_family = AF_INET;
            address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
            // Avoid charging the receiver for a 1 ms polling timer during long transfers.
            auto& done = d.data()->slot_download_done();
            done = [&, previous = std::move(done)] {
                if (previous)
                    previous();
                torrent::main_thread::callback([&] {
                    auto elapsed = std::chrono::duration<double>(
                        std::chrono::steady_clock::now() - begin).count();
                    std::cout << elapsed << " " << cpu() - initial << std::endl;
                    throw torrent::shutdown_exception();
                });
            };
            begin = std::chrono::steady_clock::now();
            d.add_peer(reinterpret_cast<sockaddr *>(&address), port);
            torrent::this_thread::scheduler()->wait_for(&tick, 20s);
            return;
        }
        torrent::this_thread::scheduler()->wait_for(&tick, 1ms);
    };
    torrent::this_thread::scheduler()->wait_for(&tick, 1ms);
    torrent::main_thread::thread()->event_loop();
    if (tick.is_scheduled())
        torrent::this_thread::scheduler()->erase(&tick);
    if (seed) {
        stop.join();
        std::cout << cpu() - initial << std::endl;
    }
    d.stop(rt::download_stop_skip_tracker);
    d.close();
    rt::download_manager()->remove(d);
    d = {}; // Release DownloadCore while the memory manager is still alive.
    torrent::cleanup();
} catch (const std::exception &error) {
    std::cerr << error.what() << std::endl;
    return 1;
}
