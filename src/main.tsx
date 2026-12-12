import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import { NotifOverlayApp } from './components/NotifOverlayApp';
import { NotifToastApp } from './components/NotifToastApp';
import './styles/app.css';

const overlayMode = new URLSearchParams(window.location.search).get('overlay');
if (overlayMode === 'notif' || overlayMode === 'toast') {
  document.documentElement.classList.add('notif-overlay-root');
}

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    {overlayMode === 'notif' ? (
      <NotifOverlayApp />
    ) : overlayMode === 'toast' ? (
      <NotifToastApp />
    ) : (
      <App />
    )}
  </React.StrictMode>
);
