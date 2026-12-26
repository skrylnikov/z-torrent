export function once<Context, Args extends unknown[], Result>(
  fn: (this: Context, ...args: Args) => Result
): (this: Context, ...args: Args) => Result {
  let called = false
  let value: Result
  return function (this: Context, ...args: Args): Result {
    if (called) return value
    called = true
    value = fn.apply(this, args)
    return value
  }
}
