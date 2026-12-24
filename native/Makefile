BLOOD ?= $(if $(wildcard .deps/blood/bin/blood),.deps/blood/bin/blood,blood)
RTC_PREFIX ?= $(if $(wildcard .deps/include/rtc),.deps,/usr/local)
export BLOOD_DB := $(CURDIR)/dist/blood-db
CXXFLAGS ?= -O3
UNAME := $(shell uname -s)
ifeq ($(UNAME),Darwin)
EXT := dylib
dist/libztio.a: CXXFLAGS += -mmacosx-version-min=15.0
RTC := libdatachannel.0.dylib
ALIAS := libdatachannel.dylib
else
EXT := so
RTC := libdatachannel.so.0.24
ALIAS := libdatachannel.so
endif

RUST_LIBRARIES := dist/libztorrent_rust.$(EXT) dist/libztorrent_rust_bench.$(EXT) dist/libztorrent_rust_native.$(EXT) dist/libztorrent_rust_storage.$(EXT)
ifeq ($(UNAME),Darwin)
$(RUST_LIBRARIES): export MACOSX_DEPLOYMENT_TARGET := 15.0
endif

.PHONY: all blood rust rust-native check test test-session test-native test-wire test-http test-v2 test-v2-rasterbar test-webrtc-session bench bench-large bench-memory bench-storage diagnose
all: blood rust
blood: dist/libztorrent.$(EXT)
rust: dist/libztorrent_rust.$(EXT) dist/ztorrent_rust.h
rust-native: dist/libztorrent_rust_native.$(EXT) dist/ztorrent_rust.h

dist/ztorrent_rust.h: rust/ztorrent.h
	mkdir -p dist
	cp $< $@

dist/libztorrent.$(EXT): blood/*.blood package.blood dist/libztio.a dist/$(RTC)
	$(BLOOD) build . --emit cdylib --emit-header dist/ztorrent.h -o $@

RUST_TARGET := rust/target
RUST_FEATURES := --features rqbit,webrtc
dist/libztorrent_rust_bench.$(EXT): RUST_TARGET := rust/target/bench
dist/libztorrent_rust_bench.$(EXT): RUST_FEATURES := --features bench,rqbit,webrtc
dist/libztorrent_rust_native.$(EXT): RUST_TARGET := rust/target/native
dist/libztorrent_rust_native.$(EXT): RUST_FEATURES := --features webrtc
dist/libztorrent_rust_storage.$(EXT): RUST_TARGET := rust/target/storage
dist/libztorrent_rust_storage.$(EXT): RUST_FEATURES := --features bench,webrtc
RUST_SOURCES := $(wildcard rust/src/*.rs rust/src/session/*.rs rust/src/session/native/*.rs)
$(RUST_LIBRARIES): $(RUST_SOURCES) rust/Cargo.toml rust/Cargo.lock rust/build.rs rust/io.cpp dist/$(RTC)
	RTC_PREFIX="$(abspath $(RTC_PREFIX))" cargo build --locked --release --manifest-path rust/Cargo.toml --target-dir $(RUST_TARGET) $(RUST_FEATURES)
	cp $(RUST_TARGET)/release/libztorrent_rust.$(EXT) $@

dist/$(RTC): $(RTC_PREFIX)/lib/$(RTC)
	mkdir -p dist
	cp -L "$(RTC_PREFIX)/lib/$(RTC)" dist/$(RTC)
	ln -sf $(RTC) dist/$(ALIAS)

dist/libztio.a: rust/io.cpp Makefile $(RTC_PREFIX)/include/rtc/rtc.hpp
	mkdir -p dist
	$(CXX) $(CXXFLAGS) -std=c++17 -DRTC_ENABLE_MEDIA=0 -fPIC -fvisibility=hidden -Wall -Wextra -I"$(RTC_PREFIX)/include" -c $< -o dist/io.o
	$(AR) rcs $@ dist/io.o

check: all
	DYLD_LIBRARY_PATH="$(CURDIR)/dist$${DYLD_LIBRARY_PATH:+:$$DYLD_LIBRARY_PATH}" \
	LD_LIBRARY_PATH="$(CURDIR)/dist$${LD_LIBRARY_PATH:+:$$LD_LIBRARY_PATH}" \
	RTC_PREFIX="$(abspath $(RTC_PREFIX))" cargo test --features rqbit,webrtc --locked --manifest-path rust/Cargo.toml
	$(CC) -std=c11 -Wall -Wextra -Werror -Idist -fsyntax-only example.c
	$(CC) -std=c11 -Wall -Wextra -Werror -Idist -DZT_RUST -fsyntax-only example.c
	ZT_ENGINE=blood python3 test/abi.py
	ZT_ENGINE=rust python3 test/abi.py

test-session: rust
	python3 test/streaming.py
	python3 test/events.py
	python3 test/memory.py
	python3 test/wire.py
	node test/mse.mjs
	python3 test/scheduler.py
	python3 test/http_session.py
	node test/http-session.mjs
	node test/session.mjs
	node test/v2.mjs

test-v2-rasterbar: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 test/v2_rasterbar.py

test-v2: rust-native
	ZT_RUST_NATIVE_ONLY=1 node test/v2.mjs

test-http: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 test/http_session.py
	ZT_RUST_NATIVE_ONLY=1 node test/http-session.mjs

test-wire: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 test/wire.py
	ZT_RUST_NATIVE_ONLY=1 node test/mse.mjs

test-native: rust-native test-wire test-v2 test-webrtc-session test-http
	ZT_RUST_NATIVE_ONLY=1 python3 test/streaming.py
	ZT_RUST_NATIVE_ONLY=1 python3 test/events.py
	ZT_RUST_NATIVE_ONLY=1 python3 test/memory.py
	ZT_RUST_NATIVE_ONLY=1 python3 test/scheduler.py
	ZT_RUST_NATIVE_ONLY=1 node test/session.mjs

test-webrtc-session: rust-native
	ZT_SESSION_RTC=1 ZT_ENGINE=rust ZT_RUST_NATIVE_ONLY=1 node test/interop.mjs

test: check test-session
	ZT_ENGINE=blood node test/interop.mjs
	ZT_ENGINE=rust node test/interop.mjs

bench: all dist/rakshasa
	python3 bench/run.py $(BENCH_ARGS)

bench-large:
	python3 bench/run.py --engines node webtorrent --mib 2048 --piece-kib 256 --runs 5 $(BENCH_ARGS)

bench-memory: all
	node test/bench.mjs

bench-storage: dist/libztorrent_rust_storage.$(EXT)
	python3 bench/storage.py $(BENCH_ARGS)

diagnose: dist/libztorrent_rust_bench.$(EXT) dist/rakshasa
	python3 bench/diagnose.py $(BENCH_ARGS)

RAK_CACHELINE ?= $(if $(filter arm64 aarch64,$(shell uname -m)),128,64)
RAK_PREFIX ?= $(if $(wildcard .deps/rakshasa/include/torrent),$(CURDIR)/.deps/rakshasa,/usr/local)
dist/rakshasa: bench/rakshasa.cpp Makefile $(RAK_PREFIX)/include/torrent/torrent.h
	mkdir -p dist
	$(CXX) $(CXXFLAGS) -std=c++20 -DLT_SMP_CACHE_BYTES=$(RAK_CACHELINE) -I"$(RAK_PREFIX)/include" $< -L"$(RAK_PREFIX)/lib" -Wl,-rpath,"$(RAK_PREFIX)/lib" -ltorrent -o $@

NODE_INCLUDE ?= $(shell node -p "require('node:path').resolve(process.execPath, '../../include/node')")
.PHONY: node
node: dist/ztorrent.node

dist/ztorrent.node: node.cpp dist/ztorrent_rust.h dist/libztorrent_rust_native.$(EXT)
ifeq ($(UNAME),Darwin)
	$(CXX) $(CXXFLAGS) -std=c++17 -Wall -Wextra -bundle -undefined dynamic_lookup -mmacosx-version-min=15.0 -I"$(NODE_INCLUDE)" -Idist $< -Ldist -lztorrent_rust_native -o $@
	install_name_tool -change "$$(otool -D dist/libztorrent_rust_native.dylib | tail -1)" @loader_path/libztorrent_rust_native.dylib $@
	codesign -f -s - $@
else
	$(CXX) $(CXXFLAGS) -std=c++17 -Wall -Wextra -fPIC -shared -I"$(NODE_INCLUDE)" -Idist $< -Ldist -lztorrent_rust_native -Wl,-rpath,'$$ORIGIN' -o $@
endif

.PHONY: test-node
test-node: node
	../node_modules/.bin/tsc --noEmit --module NodeNext --target ES2022 --strict --skipLibCheck --types node test/node-client.ts
	node test/node-binding.mjs
