import React from 'react'
import ReactDOM from 'react-dom/client'
import { netpulse } from './bridge/netpulse'
import { App } from './App'
import './i18n'
import './index.css'

// Раньше объект выставлял preload через contextBridge; теперь — мост поверх Tauri invoke.
window.netpulse = netpulse

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
)
