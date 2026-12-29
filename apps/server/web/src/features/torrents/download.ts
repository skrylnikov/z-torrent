export async function download(
  fetchFile: () => Promise<Response>,
  setError: (message: string) => void,
  path: string
): Promise<void> {
  const name = path.split(/[\\/]/).pop() || 'download'
  try {
    const picker = (
      window as Window & {
        showSaveFilePicker?: (options: { suggestedName: string }) => Promise<FileSystemFileHandle>
      }
    ).showSaveFilePicker
    const handle = picker ? await picker.call(window, { suggestedName: name }) : null
    const response = await fetchFile()
    if (handle && response.body) {
      await response.body.pipeTo(await handle.createWritable())
    } else {
      const link = document.createElement('a')
      link.href = URL.createObjectURL(await response.blob())
      link.download = name
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 60000)
    }
  } catch (e) {
    if (!(e instanceof DOMException && e.name === 'AbortError')) setError(String(e))
  }
}
