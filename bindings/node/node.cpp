// Node-API bridge for the managed Rust ABI. All blocking operations use async work.
#define NAPI_VERSION 8
#include <node_api.h>
#include "ztorrent_rust.h"
#include <memory>
#include <string>
#include <vector>

namespace {
const napi_type_tag tag{0x71a5197d7ac94cf6, 0x80e8bf7b42a4ef06};
struct Session {
    zt_session *ptr = nullptr;
    napi_threadsafe_function notify = nullptr;
    ~Session() { if (ptr) zt_session_close(ptr); }
};
using Handle = std::shared_ptr<Session>;
enum class Op { Open, Call, Close, Cancel, Subscribe };

// Rust serializes wakeups with unsubscribe. One queued signal is enough:
// the JS consumer drains the journal from its own cursor.
void wake(uintptr_t context) {
    auto fn = reinterpret_cast<napi_threadsafe_function>(context);
    napi_call_threadsafe_function(fn, nullptr, napi_tsfn_nonblocking);
}

void disconnect(void *data) {
    auto *session = static_cast<Session *>(data);
    zt_session_subscribe(session->ptr, nullptr, 0);
    napi_release_threadsafe_function(session->notify, napi_tsfn_abort);
    session->notify = nullptr;
}

void unsubscribe(napi_env env, Session *session) {
    if (!session->notify) return;
    napi_remove_env_cleanup_hook(env, disconnect, session);
    disconnect(session);
}

struct Job {
    Op op;
    Handle handle;
    std::vector<uint8_t> json, payload;
    uint32_t timeout = 0;
    napi_async_work work = nullptr;
    napi_deferred promise = nullptr;
    int32_t code = 0;
    zt_buffer out{};
    ~Job() { zt_buffer_free(&out); }
};

void execute(napi_env, void *data) {
    auto &j = *static_cast<Job *>(data);
    if (j.op == Op::Open) {
        j.code = zt_session_open(j.json.data(), j.json.size(), &j.handle->ptr, &j.out);
    } else if (j.op == Op::Call) {
        j.code = zt_session_call(j.handle->ptr, j.json.data(), j.json.size(),
                                 j.payload.data(), j.payload.size(), j.timeout, &j.out);
    } else {
        j.handle.reset();
    }
}

void free_output(napi_env, void *, void *hint) {
    std::unique_ptr<zt_buffer> out(static_cast<zt_buffer *>(hint));
    zt_buffer_free(out.get());
}

void finalize(napi_env env, void *data, void *) {
    std::unique_ptr<Handle> owner(static_cast<Handle *>(data));
    if (*owner) unsubscribe(env, owner->get());
}

void complete(napi_env env, napi_status status, void *data) {
    std::unique_ptr<Job> j(static_cast<Job *>(data));
    napi_delete_async_work(env, j->work);
    napi_value value;
    if (j->code || status != napi_ok) {
        napi_value message, code;
        if (j->out.len) {
            napi_create_string_utf8(env, reinterpret_cast<char *>(j->out.data), j->out.len, &message);
        } else {
            napi_create_string_utf8(env, "Native operation cancelled", NAPI_AUTO_LENGTH, &message);
        }
        napi_create_error(env, nullptr, message, &value);
        napi_create_int32(env, j->code, &code);
        napi_set_named_property(env, value, "code", code);
        napi_reject_deferred(env, j->promise, value);
        return;
    }
    if (j->op == Op::Open) {
        napi_create_object(env, &value);
        napi_type_tag_object(env, value, &tag);
        napi_wrap(env, value, new Handle(std::move(j->handle)), finalize, nullptr, nullptr);
    } else if (j->op == Op::Close) {
        napi_get_undefined(env, &value);
    } else {
        auto output = std::make_unique<zt_buffer>(j->out);
        if (j->out.len && napi_create_external_buffer(env, j->out.len, j->out.data, free_output,
                                                       output.get(), &value) == napi_ok) {
            output.release();
            j->out = {};
        } else {
            napi_create_buffer_copy(env, j->out.len, j->out.data, nullptr, &value);
        }
    }
    napi_resolve_deferred(env, j->promise, value);
}

bool copy(napi_env env, napi_value input, std::vector<uint8_t> &dest, size_t max) {
    void *ptr = nullptr;
    size_t len = 0;
    bool buffer = false;
    if (napi_is_buffer(env, input, &buffer) != napi_ok || !buffer ||
        napi_get_buffer_info(env, input, &ptr, &len) != napi_ok || len > max) return false;
    if (len) {
        auto *start = static_cast<uint8_t *>(ptr);
        dest.assign(start, start + len);
    }
    return true;
}

template<Op op> napi_value submit(napi_env env, napi_callback_info info) {
    napi_value args[4], result, label;
    size_t argc = 4;
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    auto invalid = [&]() -> napi_value {
        napi_throw_type_error(env, nullptr, "Invalid native operation or closed session");
        return nullptr;
    };
    if (argc != (op == Op::Call ? 4u : op == Op::Subscribe ? 2u : 1u)) return invalid();
    auto job = std::make_unique<Job>();
    job->op = op;
    Handle *owner = nullptr;
    if (op == Op::Open) {
        if (!copy(env, args[0], job->json, 1 << 20)) return invalid();
        job->handle = std::make_shared<Session>();
    } else {
        bool valid = false;
        void *raw = nullptr;
        if (napi_check_object_type_tag(env, args[0], &tag, &valid) != napi_ok || !valid ||
            napi_unwrap(env, args[0], &raw) != napi_ok || !raw) return invalid();
        owner = static_cast<Handle *>(raw);
        if (!*owner) return invalid();
        auto *session = owner->get();
        if (op == Op::Subscribe) {
            napi_valuetype type;
            if (session->notify || napi_typeof(env, args[1], &type) != napi_ok ||
                type != napi_function) return invalid();
            napi_create_string_utf8(env, "ztorrent.events", NAPI_AUTO_LENGTH, &label);
            if (napi_create_threadsafe_function(env, args[1], nullptr, label, 1, 1,
                    nullptr, nullptr, nullptr, nullptr, &session->notify) != napi_ok)
                return invalid();
            if (napi_add_env_cleanup_hook(env, disconnect, session) != napi_ok) {
                disconnect(session);
                return invalid();
            }
            if (zt_session_subscribe(session->ptr, wake,
                    reinterpret_cast<uintptr_t>(session->notify)) != 0) {
                unsubscribe(env, session);
                return invalid();
            }
            napi_get_undefined(env, &result);
            return result;
        }
        if (op == Op::Cancel || op == Op::Close) unsubscribe(env, session);
        if (op == Op::Cancel) {
            zt_session_cancel((*owner)->ptr);
            napi_get_undefined(env, &result);
            return result;
        }
        if (op == Op::Call && (!copy(env, args[1], job->json, 1 << 20) ||
            !copy(env, args[2], job->payload, 64 << 20) ||
            napi_get_value_uint32(env, args[3], &job->timeout) != napi_ok)) return invalid();
        job->handle = *owner;
    }
    napi_create_string_utf8(env, "ztorrent.session", NAPI_AUTO_LENGTH, &label);
    if (napi_create_promise(env, &job->promise, &result) != napi_ok ||
        napi_create_async_work(env, nullptr, label, execute, complete, job.get(), &job->work) != napi_ok)
        return invalid();
    if (op == Op::Close) owner->reset();
    if (napi_queue_async_work(env, job->work) != napi_ok) {
        if (op == Op::Close) *owner = job->handle;
        napi_delete_async_work(env, job->work);
        return invalid();
    }
    job.release();
    return result;
}
}

NAPI_MODULE_INIT() {
    napi_property_descriptor api[] = {
        {"open", nullptr, submit<Op::Open>, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"call", nullptr, submit<Op::Call>, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"subscribe", nullptr, submit<Op::Subscribe>, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"cancel", nullptr, submit<Op::Cancel>, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"close", nullptr, submit<Op::Close>, nullptr, nullptr, nullptr, napi_default, nullptr},
    };
    napi_value abi;
    napi_create_uint32(env, 1, &abi);
    napi_set_named_property(env, exports, "abiVersion", abi);
    napi_define_properties(env, exports, 5, api);
    return exports;
}
