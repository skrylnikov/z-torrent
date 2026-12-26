BLOOD ?= $(if $(wildcard .deps/blood/bin/blood),.deps/blood/bin/blood,blood)
RTC_PREFIX ?= $(if $(wildcard .deps/include/rtc),.deps,/usr/local)
export BLOOD_DB := $(CURDIR)/dist/blood-experiment-db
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

RUST_LIBRARIES := dist/libztorrent_rust_rtc.$(EXT) dist/libztorrent_rust.$(EXT) dist/libztorrent_rust_bench.$(EXT) dist/libztorrent_rust_native.$(EXT) dist/libztorrent_rust_storage.$(EXT)
ifeq ($(UNAME),Darwin)
$(RUST_LIBRARIES): export MACOSX_DEPLOYMENT_TARGET := 15.0
endif

.PHONY: rust-rtc test-rtc-session all blood rust rust-native check test test-session test-native test-wire test-http test-v2 test-v2-rasterbar test-webrtc-session bench bench-large bench-memory bench-storage diagnose
all: blood rust
blood: dist/libztorrent.$(EXT)
rust: dist/libztorrent_rust.$(EXT) dist/ztorrent_rust.h
rust-rtc: dist/libztorrent_rust_rtc.$(EXT) dist/ztorrent_rust.h
test-rtc-session: rust-rtc
	ZT_RTC_BUILD=1 ZT_SESSION_RTC=1 ZT_ENGINE=rust ZT_RUST_NATIVE_ONLY=1 node ../tests/native/interop.mjs
rust-native: dist/libztorrent_rust_native.$(EXT) dist/ztorrent_rust.h

dist/ztorrent_rust.h: ../crates/engine/ztorrent.h
	mkdir -p dist
	cp $< $@

dist/libztorrent.$(EXT): ../experiments/blood/src/*.blood ../experiments/blood/package.blood dist/libztio.a dist/$(RTC)
	mkdir -p ../experiments/blood/dist
	cp dist/libztio.a dist/$(ALIAS) ../experiments/blood/dist/
	cd ../experiments/blood && "$(abspath $(shell command -v $(BLOOD)))" build . --emit cdylib --emit-header "$(CURDIR)/dist/ztorrent.h" -o "$(abspath $@)"

RUST_TARGET := ../crates/engine/target
RUST_FEATURES := --features rqbit,webrtc
dist/libztorrent_rust_rtc.$(EXT): RUST_TARGET := ../crates/engine/target/rtc
dist/libztorrent_rust_rtc.$(EXT): RUST_FEATURES := --features webrtc-rtc
dist/libztorrent_rust_bench.$(EXT): RUST_TARGET := ../crates/engine/target/bench
dist/libztorrent_rust_bench.$(EXT): RUST_FEATURES := --features bench,rqbit,webrtc
dist/libztorrent_rust_native.$(EXT): RUST_TARGET := ../crates/engine/target/native
dist/libztorrent_rust_native.$(EXT): RUST_FEATURES := --features webrtc
dist/libztorrent_rust_storage.$(EXT): RUST_TARGET := ../crates/engine/target/storage
dist/libztorrent_rust_storage.$(EXT): RUST_FEATURES := --features bench,webrtc
RUST_SOURCES := $(wildcard ../crates/engine/src/*.rs ../crates/engine/src/session/*.rs ../crates/engine/src/session/native/*.rs ../crates/engine/src/session/native/*/*.rs)
$(RUST_LIBRARIES): $(RUST_SOURCES) ../crates/engine/Cargo.toml ../crates/engine/Cargo.lock ../crates/engine/build.rs ../crates/engine/io.cpp dist/$(RTC)
	RTC_PREFIX="$(abspath $(RTC_PREFIX))" cargo build --locked --release --manifest-path ../crates/engine/Cargo.toml --target-dir $(RUST_TARGET) $(RUST_FEATURES)
	cp $(RUST_TARGET)/release/libztorrent_rust.$(EXT) $@

dist/$(RTC): $(RTC_PREFIX)/lib/$(RTC)
	mkdir -p dist
	cp -L "$(RTC_PREFIX)/lib/$(RTC)" dist/$(RTC)
	ln -sf $(RTC) dist/$(ALIAS)

dist/libztio.a: ../crates/engine/io.cpp Makefile $(RTC_PREFIX)/include/rtc/rtc.hpp
	mkdir -p dist
	$(CXX) $(CXXFLAGS) -std=c++17 -DRTC_ENABLE_MEDIA=0 -fPIC -fvisibility=hidden -Wall -Wextra -I"$(RTC_PREFIX)/include" -c $< -o dist/io.o
	$(AR) rcs $@ dist/io.o

check: all
	DYLD_LIBRARY_PATH="$(CURDIR)/dist$${DYLD_LIBRARY_PATH:+:$$DYLD_LIBRARY_PATH}" \
	LD_LIBRARY_PATH="$(CURDIR)/dist$${LD_LIBRARY_PATH:+:$$LD_LIBRARY_PATH}" \
	RTC_PREFIX="$(abspath $(RTC_PREFIX))" cargo test --features rqbit,webrtc --locked --manifest-path ../crates/engine/Cargo.toml
	$(CC) -std=c11 -Wall -Wextra -Werror -Idist -fsyntax-only ../bindings/c/example.c
	$(CC) -std=c11 -Wall -Wextra -Werror -Idist -DZT_RUST -fsyntax-only ../bindings/c/example.c
	ZT_ENGINE=blood python3 ../tests/native/abi.py
	ZT_ENGINE=rust python3 ../tests/native/abi.py

test-session: rust
	python3 ../tests/native/streaming.py
	python3 ../tests/native/events.py
	python3 ../tests/native/memory.py
	python3 ../tests/native/wire.py
	node ../tests/native/mse.mjs
	python3 ../tests/native/scheduler.py
	python3 ../tests/native/http_session.py
	node ../tests/native/http-session.mjs
	node ../tests/native/session.mjs
	node ../tests/native/v2.mjs

test-v2-rasterbar: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/v2_rasterbar.py

test-v2: rust-native
	ZT_RUST_NATIVE_ONLY=1 node ../tests/native/v2.mjs

test-http: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/http_session.py
	ZT_RUST_NATIVE_ONLY=1 node ../tests/native/http-session.mjs

test-wire: rust-native
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/wire.py
	ZT_RUST_NATIVE_ONLY=1 node ../tests/native/mse.mjs

test-native: rust-native test-wire test-v2 test-webrtc-session test-http
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/streaming.py
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/events.py
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/memory.py
	ZT_RUST_NATIVE_ONLY=1 python3 ../tests/native/scheduler.py
	ZT_RUST_NATIVE_ONLY=1 node ../tests/native/session.mjs

test-webrtc-session: rust-native
	ZT_SESSION_RTC=1 ZT_ENGINE=rust ZT_RUST_NATIVE_ONLY=1 node ../tests/native/interop.mjs

test: check test-session
	ZT_ENGINE=blood node ../tests/native/interop.mjs
	ZT_ENGINE=rust node ../tests/native/interop.mjs

bench: all dist/rakshasa
	python3 ../benchmarks/native/run.py $(BENCH_ARGS)

bench-large:
	python3 ../benchmarks/native/run.py --engines node webtorrent --mib 2048 --piece-kib 256 --runs 5 $(BENCH_ARGS)

bench-memory: all
	node ../tests/native/bench.mjs

bench-storage: dist/libztorrent_rust_storage.$(EXT)
	python3 ../benchmarks/native/storage.py $(BENCH_ARGS)

diagnose: dist/libztorrent_rust_bench.$(EXT) dist/rakshasa
	python3 ../benchmarks/native/diagnose.py $(BENCH_ARGS)

RAK_CACHELINE ?= $(if $(filter arm64 aarch64,$(shell uname -m)),128,64)
RAK_PREFIX ?= $(if $(wildcard .deps/rakshasa/include/torrent),$(CURDIR)/.deps/rakshasa,/usr/local)
dist/rakshasa: ../benchmarks/native/rakshasa.cpp Makefile $(RAK_PREFIX)/include/torrent/torrent.h
	mkdir -p dist
	$(CXX) $(CXXFLAGS) -std=c++20 -DLT_SMP_CACHE_BYTES=$(RAK_CACHELINE) -I"$(RAK_PREFIX)/include" $< -L"$(RAK_PREFIX)/lib" -Wl,-rpath,"$(RAK_PREFIX)/lib" -ltorrent -o $@

NODE_INCLUDE ?= $(shell node -p "require('node:path').resolve(process.execPath, '../../include/node')")
.PHONY: node
node: dist/ztorrent.node

dist/ztorrent.node: ../bindings/node/node.cpp dist/ztorrent_rust.h dist/libztorrent_rust_native.$(EXT)
ifeq ($(UNAME),Darwin)
	$(CXX) $(CXXFLAGS) -std=c++17 -Wall -Wextra -bundle -undefined dynamic_lookup -mmacosx-version-min=15.0 -I"$(NODE_INCLUDE)" -Idist $< -Ldist -lztorrent_rust_native -o $@
	install_name_tool -change "$$(otool -D dist/libztorrent_rust_native.dylib | tail -1)" @loader_path/libztorrent_rust_native.dylib $@
	codesign -f -s - $@
else
	$(CXX) $(CXXFLAGS) -std=c++17 -Wall -Wextra -fPIC -shared -I"$(NODE_INCLUDE)" -Idist $< -Ldist -lztorrent_rust_native -Wl,-rpath,'$$ORIGIN' -o $@
endif

.PHONY: test-node
test-node: node
	../node_modules/.bin/tsc --noEmit --module NodeNext --target ES2022 --strict --skipLibCheck --types node ../tests/native/node-client.ts
	node ../tests/native/node-binding.mjs
