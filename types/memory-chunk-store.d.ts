declare module "memory-chunk-store" {
  import ChunkStore = require("chunk-store");

  interface MemoryChunkStoreOptions {
    length?: number;
  }

  const MemoryChunkStore: {
    (chunkLength: number, opts?: MemoryChunkStoreOptions): MemoryChunkStore;
    new (chunkLength: number, opts?: MemoryChunkStoreOptions): MemoryChunkStore;
  };

  interface MemoryChunkStore extends ChunkStore {

    put(index: number, buf: Buffer, cb: (err?: Error) => void): void;
    get(index: number, cb: (err: Error | null, buf?: Buffer) => void): void;
    get(
      index: number,
      opts: { offset?: number; length?: number },
      cb: (err: Error | null, buf?: Buffer) => void,
    ): void;
    close(cb: (err?: Error) => void): void;
    destroy(cb: (err?: Error) => void): void;

    chunkLength: number;
    length: number;
    lastChunkLength: number;
  }

  export = MemoryChunkStore;
}
