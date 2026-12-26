import { createRoot } from 'react-dom/client';
import App from './app';
import './styles/tokens.css';
import './styles/palettes.css';
import './styles/base.css';
import './styles/components.css';
import './styles/shell.css';

// A page chunk from before an update no longer exists: load the new version.
addEventListener('vite:preloadError', () => {
  const last = Number(sessionStorage.getItem('rspanel.reload') || 0);
  if (Date.now() - last > 10_000) {
    sessionStorage.setItem('rspanel.reload', String(Date.now()));
    location.reload();
  }
});
createRoot(document.getElementById('root')!).render(<App />);
