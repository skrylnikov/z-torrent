import type { ParseArgsOptionsConfig } from 'node:util'

// Preserve explicit boolean values such as --stats=false and --private false.
export function cliArgs(options: ParseArgsOptionsConfig): string[] {
  const flags = new Map<string, string>()
  for (const [name, option] of Object.entries(options)) {
    if (option.type !== 'boolean') continue
    flags.set('--' + name, name)
    if (option.short) flags.set('-' + option.short, name)
  }
  const args = process.argv.slice(2)
  for (let i = 0; i < args.length && args[i] !== '--'; i++) {
    const arg = args[i]!
    const flag = arg.replace(/=(true|false)$/, '')
    const name = flags.get(flag)
    if (!name) continue
    const value = flag === arg ? args[i + 1] : arg.slice(flag.length + 1)
    if (value !== 'false' && value !== 'true') continue
    args[i] = (value === 'false' ? '--no-' : '--') + name
    if (flag === arg) args.splice(i + 1, 1)
  }
  return args
}

export function integerOption(
  name: string,
  value: string,
  min: number,
  max = Number.MAX_SAFE_INTEGER
): number {
  const number = Number(value)
  if (!value.trim() || !Number.isSafeInteger(number) || number < min || number > max)
    throw new Error('Invalid --' + name)
  return number
}
