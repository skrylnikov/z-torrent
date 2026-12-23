export function encodeFilePath(path: string): string {
  return path.split(/[/\\]/).map(encodeURIComponent).join('/')
}
