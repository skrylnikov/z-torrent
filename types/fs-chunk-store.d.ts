declare module "fs-chunk-store" {
  interface FSChunkStoreOptions {
    length?: number;
    path?: string;
  }

  class FSChunkStore {
    constructor(chunkLength: number, opts?: FSChunkStoreOptions);

    put(index: number, buf: Uint8Array, cb: (err?: Error) => void): void;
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

  export = FSChunkStore;
}
