declare module 'last-one-wins' {
  type AsyncFunction<T = unknown> = (opts: T, cb: (err?: Error | null) => void) => void

  function lastOneWins<T = unknown>(fn: AsyncFunction<T>): AsyncFunction<T>

  export default lastOneWins
}
