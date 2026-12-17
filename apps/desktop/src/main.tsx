import React from 'react';
import ReactDOM from 'react-dom/client';
import { App } from './App';
import { createBridge } from './bridge';
import { Store } from './store';
import './styles.css';

async function boot() {
  const bridge = await createBridge();
  const store = new Store(bridge);
  await store.start();
  ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
    <React.StrictMode>
      <App store={store} />
    </React.StrictMode>,
  );
}

boot().catch((error: unknown) => {
  document.getElementById('root')!.textContent = `anime-levisione could not start: ${String(error)}`;
});
