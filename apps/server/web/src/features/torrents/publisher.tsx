import { Button, FileInput, Modal, Stack, Text, TextInput } from '@mantine/core'
import { FilePlus } from 'lucide-react'
import { useState, type ReactElement } from 'react'

import { tr } from '../../language.js'

export function Publisher(): ReactElement {
  const [opened, open] = useState(false)
  const title = tr('Создать подписанный торрент', 'Create signed torrent')
  return (
    <>
      <button title={title} aria-label={title} onClick={() => open(true)}>
        <FilePlus />
      </button>
      {opened && <Editor close={() => open(false)} />}
    </>
  )
}

function Editor({ close }: { close: () => void }): ReactElement {
  const [file, setFile] = useState<File | null>(null)
  const [cert, setCert] = useState<File | null>(null)
  const [key, setKey] = useState<File | null>(null)
  const [id, setId] = useState('')
  const [url, setUrl] = useState('')
  const [error, setError] = useState('')
  const [progress, setProgress] = useState<number | null>(null)
  const busy = progress !== null
  async function save(): Promise<void> {
    if (!file || !cert || !key || busy) return
    setError('')
    setProgress(0)
    try {
      const { createSignedTorrent } = await import('./signing.js')
      const blob = await createSignedTorrent(file, cert, key, id.trim(), url.trim(), setProgress)
      const a = document.createElement('a')
      a.href = URL.createObjectURL(blob)
      a.download = file.name + '.torrent'
      a.click()
      setTimeout(() => URL.revokeObjectURL(a.href), 60000)
      close()
    } catch (e) {
      setError(String(e))
      setProgress(null)
    }
  }
  return (
    <Modal
      opened
      title={tr('Создать подписанный торрент · v1', 'Create signed torrent · v1')}
      onClose={close}
      withCloseButton={!busy}
      closeOnEscape={!busy}
      closeOnClickOutside={!busy}
    >
      {!crypto.subtle ? (
        <Text>{tr('Нужен HTTPS или localhost', 'Requires HTTPS or localhost')}</Text>
      ) : (
        <Stack gap="sm">
          <Text size="sm">
            {tr(
              'Файл и ключ остаются в браузере. Сертификат будет в .torrent.',
              'The file and key stay in your browser. The certificate is included in the .torrent.'
            )}
          </Text>
          <FileInput
            disabled={busy}
            required
            label={tr('Исходный файл', 'Source file')}
            onChange={setFile}
          />
          <TextInput
            disabled={busy}
            required
            label={tr('Издатель', 'Publisher ID')}
            placeholder="org.example"
            onChange={(e) => setId(e.currentTarget.value)}
          />
          <FileInput
            disabled={busy}
            required
            label={tr('Сертификат X.509', 'X.509 certificate')}
            onChange={setCert}
          />
          <FileInput
            disabled={busy}
            required
            label={tr('Закрытый ключ RSA · PKCS#8 PEM', 'RSA private key · PKCS#8 PEM')}
            onChange={setKey}
          />
          <TextInput
            disabled={busy}
            label={tr('URL обновлений BEP 39', 'BEP 39 update URL')}
            placeholder="https://example.org/update"
            onChange={(e) => setUrl(e.currentTarget.value)}
          />
          {error && (
            <Text role="alert" c="red">
              {error}
            </Text>
          )}
          <Button
            disabled={!file || !cert || !key || !id.trim() || busy}
            onClick={() => void save()}
          >
            {busy ? progress + '%' : tr('Сохранить .torrent', 'Save .torrent')}
          </Button>
        </Stack>
      )}
    </Modal>
  )
}
