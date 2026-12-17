import { useState } from 'react';
import { PROVIDERS, animeKey } from '../bridge/types';
import { EmptyBlock, ErrorBlock, Loading, PosterCard } from '../components/ui';
import type { Store, State } from '../store';

type AudioFilter = 'all' | 'dub' | 'sub';

export function Search({ store, state }: { store: Store; state: State }) {
  const [provider, setProvider] = useState('all');
  const [audio, setAudio] = useState<AudioFilter>('all');
  const library = state.library;
  if (state.query.trim() === '') {
    return (
      <div className="content-inner">
        <div className="section">
          <h1 className="header-title">Find something worth staying up for.</h1>
        </div>
        {library && library.recent_searches.length > 0 && (
          <div className="section">
            <div className="muted small" style={{ letterSpacing: 2, marginBottom: 6 }}>
              RECENT SEARCHES
            </div>
            <div className="chips">
              {library.recent_searches.map((query) => (
                <button key={query} className="chip" onClick={() => store.setQuery(query, true)}>
                  {query}
                </button>
              ))}
            </div>
          </div>
        )}
      </div>
    );
  }
  const filtered = state.results.filter(
    (anime) =>
      (provider === 'all' || anime.provider === provider) &&
      (audio === 'all' || (audio === 'dub' ? anime.dub : !anime.dub)),
  );
  const nothing = !state.searching && !state.searchError && filtered.length === 0;
  return (
    <div className="content-inner">
      <div className="row" style={{ gap: 16 }}>
        <div className="chips">
          <button className={`chip ${provider === 'all' ? 'active' : ''}`} onClick={() => setProvider('all')}>
            All
          </button>
          {PROVIDERS.map((item) => (
            <button
              key={item.id}
              className={`chip ${provider === item.id ? 'active' : ''}`}
              onClick={() => setProvider(item.id)}
            >
              {item.label}
            </button>
          ))}
        </div>
        <div className="chips">
          {(['all', 'dub', 'sub'] as const).map((value) => (
            <button key={value} className={`chip sm ${audio === value ? 'active' : ''}`} onClick={() => setAudio(value)}>
              {value === 'all' ? 'All audio' : value === 'dub' ? 'ITA dub' : 'Subtitled'}
            </button>
          ))}
        </div>
      </div>
      {state.searchError && (
        <div className="section">
          <ErrorBlock title="Search unavailable" hint={state.searchError} onRetry={() => store.setQuery(state.query, true)} />
        </div>
      )}
      {state.searching && <Loading label={`Searching ${state.query.trim()}…`} />}
      {nothing && (
        <div className="section">
          <EmptyBlock title="No matches yet" hint="Try a different title or relax the filters." />
        </div>
      )}
      <div className="grid" style={{ marginTop: 18 }}>
        {filtered.map((anime) => (
          <PosterCard key={animeKey(anime)} anime={anime} onOpen={(item) => void store.open(item)} />
        ))}
      </div>
    </div>
  );
}
