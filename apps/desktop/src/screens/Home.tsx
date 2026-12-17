import type { Anime, ResumePoint } from '../bridge/types';
import { PROVIDERS, audioLabel, formatTime, providerLabel } from '../bridge/types';
import { Icon, Loading, Poster, PosterCard, SectionHeading } from '../components/ui';
import type { Store } from '../store';
import type { State } from '../store';

export function hero(catalogue: Anime[]): Anime | null {
  return catalogue.find((anime) => anime.cover_url) ?? catalogue[0] ?? null;
}

export function Home({ store, state }: { store: Store; state: State }) {
  const feature = hero(state.catalogue);
  const library = state.library;
  return (
    <div className="content-inner">
      {feature && (
        <section className="hero">
          <div className="hero-bg">
            <Poster anime={feature} />
          </div>
          <div className="hero-poster">
            <Poster anime={feature} />
          </div>
          <div className="copy">
            <div className="eyebrow">YOUR NEXT OBSESSION</div>
            <h1>{feature.title}</h1>
            <div className="meta">
              {providerLabel(feature.provider)} • {audioLabel(feature)}
            </div>
            <div className="actions">
              <button className="btn" onClick={() => void store.open(feature)}>
                <Icon name="play" size={18} /> Explore episodes
              </button>
              <button
                className="btn ghost icon"
                title={library?.watchlist.some((a) => same(a, feature)) ? 'In My List' : 'Add to My List'}
                onClick={() => void store.toggleWatchlist(feature)}
              >
                <Icon name={library?.watchlist.some((a) => same(a, feature)) ? 'check' : 'add'} />
              </button>
            </div>
          </div>
        </section>
      )}
      {state.catalogueLoading && state.catalogue.length === 0 && <Loading label="Finding fresh episodes…" />}
      {state.catalogueError && (
        <section className="section">
          <div className="block">
            <h3>The catalogue couldn't load</h3>
            <p>{state.catalogueError}</p>
            <button className="btn ghost sm" onClick={() => void store.loadCatalogue()}>
              Try again
            </button>
          </div>
        </section>
      )}
      {library && library.resume.length > 0 && (
        <section className="section">
          <SectionHeading title="Pick up where you left off" subtitle="Your next scene is waiting" />
          <div className="rail wide">
            {library.resume.map((point) => (
              <ContinueCard key={`${point.anime.provider}:${point.anime.id}:${point.episode.id}`} point={point} onPlay={() => void store.play(point.anime, point.episode)} />
            ))}
          </div>
        </section>
      )}
      {library && library.watchlist.length > 0 && (
        <section className="section">
          <SectionHeading title="Your list" subtitle="Saved for a good night in" />
          <div className="rail">
            {library.watchlist.map((anime) => (
              <PosterCard key={`${anime.provider}:${anime.id}`} anime={anime} onOpen={(item) => void store.open(item)} />
            ))}
          </div>
        </section>
      )}
      {PROVIDERS.map(({ id, label }) => {
        const titles = state.catalogue.filter((anime) => anime.provider === id);
        if (titles.length === 0) return null;
        return (
          <section className="section" key={id}>
            <SectionHeading title={`Fresh on ${label}`} subtitle="New episodes. Less browsing." />
            <div className="rail">
              {titles.map((anime) => (
                <PosterCard key={`${anime.provider}:${anime.id}`} anime={anime} onOpen={(item) => void store.open(item)} />
              ))}
            </div>
          </section>
        );
      })}
      {state.catalogue.length > 0 && (
        <div className="section">
          <button className="btn ghost sm" onClick={() => void store.loadCatalogue()} disabled={state.catalogueLoading}>
            <Icon name="refresh" size={16} /> Refresh releases
          </button>
        </div>
      )}
    </div>
  );
}

function ContinueCard({ point, onPlay }: { point: ResumePoint; onPlay: () => void }) {
  const ratio = point.duration_seconds > 0 ? Math.min(1, point.position_seconds / point.duration_seconds) : 0;
  return (
    <button className="continue-card" onClick={onPlay}>
      <div className="thumb">
        <Poster anime={point.anime} />
        <span className="play">
          <Icon name="play" size={40} />
        </span>
      </div>
      <div className="progress">
        <i style={{ width: `${ratio * 100}%` }} />
      </div>
      <div className="body">
        <strong>{point.anime.title}</strong>
        <span>
          Episode {point.episode.number} • {formatTime(point.position_seconds)}
        </span>
      </div>
    </button>
  );
}

function same(a: Anime, b: Anime): boolean {
  return a.provider === b.provider && a.id === b.id;
}
