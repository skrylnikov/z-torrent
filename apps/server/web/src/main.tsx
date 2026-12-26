import '@mantine/core/styles.css'
import { MantineProvider } from '@mantine/core'
import { createRoot } from 'react-dom/client'

import { App } from './app.js'
import './style.css'

createRoot(document.getElementById('root')!).render(
  <MantineProvider
    theme={{
      defaultRadius: 'md',
      fontFamily: '-apple-system, BlinkMacSystemFont, system-ui, sans-serif',
    }}
  >
    <App />
  </MantineProvider>
)
