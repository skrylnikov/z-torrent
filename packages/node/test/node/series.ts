import { promisify } from 'node:util'

type Done = (err: Error | null) => void

export function series(steps: Array<(done: Done) => void>, done: Done): void {
  async function run(): Promise<void> {
    for (const step of steps) await promisify(step)()
  }
  void run().then(() => done(null), done)
}
