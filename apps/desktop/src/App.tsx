import { useEffect, useRef } from 'react';
import { AudioPromptDialog, UpdateDialog } from './components/Dialogs';
import { NowPlaying } from './components/NowPlaying';
import { Icon, type IconName } from './components/ui';
import type { Screen } from './store';
import { useStore, type Store } from './store';
import { Detail } from './screens/Detail';
import { Downloads } from './screens/Downloads';
import { Home } from './screens/Home';
import { Library } from './screens/Library';
import { Search } from './screens/Search';
import { Settings } from './screens/Settings';

const NAV: { id: Screen; label: string; icon: IconName; key: string }[] = [
  { id: 'home', label: 'Home', icon: 'home', key: '1' },
  { id: 'search', label: 'Search', icon: 'search', key: '2' },
  { id: 'library', label: 'My List', icon: 'list', key: '3' },
  { id: 'downloads', label: 'Downloads', icon: 'download', key: '4' },
  { id: 'settings', label: 'Settings', icon: 'settings', key: '5' },
];

export function App({ store }: { store: Store }) {
  const state = useStore(store);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (state.searchFocus > 0) searchRef.current?.focus();
  }, [state.searchFocus]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing = !!target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable);
      if (event.key === '/' && !typing) {
        event.preventDefault();
        store.focusSearch();
        return;
      }
      if (typing) return;
      if (event.key === 'Escape' && state.detail) store.closeDetail();
      if (!event.ctrlKey && !event.metaKey && !event.altKey) {
        const item = NAV.find((entry) => entry.key === event.key);
        if (item) store.setScreen(item.id);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [store, state.detail]);

  if (!state.info) {
    return (
      <div className="splash">
        <div className="box">
          <img src="/icon.svg" alt="" width={72} height={72} style={{ borderRadius: 16 }} />
          <h1>anime-levisione</h1>
          <p>Loading your library…</p>
        </div>
      </div>
    );
  }
  if (state.info.startup_error) {
    return (
      <div className="splash">
        <div className="box">
          <img src="/icon.svg" alt="" width={72} height={72} style={{ borderRadius: 16 }} />
          <h1>The library is in use</h1>
          <p className="code" style={{ marginTop: 10, whiteSpace: 'pre-wrap' }}>
            {state.info.startup_error}
          </p>
          <p style={{ marginTop: 10 }}>
            Close the other anime-levisione window or terminal session, or start this one with{' '}
            <span className="code">--data-dir</span> pointing at another library.
          </p>
          <button className="btn" onClick={() => void store.retryOpen()}>
            <Icon name="refresh" size={16} /> Try again
          </button>
        </div>
      </div>
    );
  }

  const privateMode = state.settings?.private_mode ?? false;
  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <img src="/icon.svg" alt="" />
          <div>
            <div className="brand-name">anime-levisione</div>
            {privateMode ? (
              <span className="pill muted">
                <Icon name="eyeOff" size={12} /> Private
              </span>
            ) : (
              <span className="pill" style={{ background: 'transparent', paddingLeft: 0 }}>
                v{state.info?.version}
              </span>
            )}
          </div>
        </div>
        <nav className="nav">
          {NAV.map((item) => (
            <button
              key={item.id}
              className={`nav-item ${state.screen === item.id && !state.detail ? 'active' : ''}`}
              onClick={() => store.setScreen(item.id)}
            >
              <Icon name={item.icon} />
              {item.label}
              <kbd>{item.key}</kbd>
            </button>
          ))}
        </nav>
        <div className="sidebar-footer">
          <div>
            <span className={`dot ${state.user ? 'on' : ''}`} />
            {state.user || 'Local library'}
          </div>
          {state.settings && !state.settings.private_mode && state.user ? (
            <div>
              <button className="btn quiet sm" disabled={!store.canSync} onClick={() => void store.sync(false)}>
                Sync now
              </button>
            </div>
          ) : (
            <div>Connect a bot in Settings to sync.</div>
          )}
          {state.info.demo && <div style={{ marginTop: 6 }}>Offline demo · nothing is saved.</div>}
        </div>
      </aside>

      <header className="header">
        <div className="search">
          <span className="icon">
            <Icon name="search" />
          </span>
          <input
            ref={searchRef}
            value={state.query}
            placeholder="Titles, worlds, your next favourite…"
            spellCheck={false}
            onChange={(event) => store.setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter') store.setQuery(state.query, true);
              if (event.key === 'Escape' && state.query) store.setQuery('');
            }}
          />
          {state.query ? (
            <button className="clear" onClick={() => store.setQuery('')} title="Clear search">
              <Icon name="close" size={16} />
            </button>
          ) : (
            <kbd>/</kbd>
          )}
        </div>
        {state.searching && <span className="spinner" />}
        {state.detail && (
          <button className="btn ghost sm" onClick={() => store.closeDetail()}>
            <Icon name="back" size={15} /> Back
          </button>
        )}
      </header>

      <main className="content">
        {state.detail ? (
          <Detail store={store} state={state} />
        ) : state.screen === 'home' ? (
          <Home store={store} state={state} />
        ) : state.screen === 'search' ? (
          <Search store={store} state={state} />
        ) : state.screen === 'library' ? (
          <Library store={store} state={state} />
        ) : state.screen === 'downloads' ? (
          <Downloads store={store} state={state} />
        ) : (
          <Settings store={store} state={state} />
        )}
      </main>

      <NowPlaying store={store} state={state} />

      {state.message && (
        <div className={`snackbar ${state.message.error ? 'error' : ''}`} role="status">
          {state.message.text}
        </div>
      )}
      {state.prompt && <AudioPromptDialog store={store} prompt={state.prompt} />}
      {state.update && state.info && <UpdateDialog store={store} update={state.update} version={state.info.version} />}
    </div>
  );
}
