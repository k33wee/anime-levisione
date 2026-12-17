import { audioLabel, episodeLabel, formatTime, providerLabel } from '../bridge/types';
import type { Anime, Episode } from '../bridge/types';
import { ErrorBlock, Icon, Loading, Poster } from '../components/ui';
import type { Store, State } from '../store';

export function Detail({ store, state }: { store: Store; state: State }) {
  const detail = state.detail;
  if (!detail) return null;
  const { anime } = detail;
  const library = state.library;
  const inList = library?.watchlist.some((item) => same(item, anime)) ?? false;
  const resume = library?.resume.find((point) => same(point.anime, anime));
  const target = resume?.episode ?? detail.next;
  const offlineFor = (episode: Episode) =>
    state.offline.find((entry) => same(entry.anime, anime) && entry.episode.number === episode.number);
  const meta = [anime.year, anime.kind, anime.score && `★ ${anime.score}`, audioLabel(anime)]
    .filter(Boolean)
    .join('  •  ');
  return (
    <div className="content-inner">
      <section className="detail-hero">
        <Poster anime={anime} />
        <div className="shade" />
        <button className="btn icon ghost back" onClick={() => store.closeDetail()} title="Back (Esc)">
          <Icon name="back" />
        </button>
        <div className="copy">
          <div className="provider">{providerLabel(anime.provider)}</div>
          <h1>{anime.title}</h1>
          <div className="meta">{meta}</div>
        </div>
      </section>
      <div className="detail-body">
        <div className="actions">
          <button
            className="btn"
            disabled={!target}
            onClick={() => target && void store.play(anime, target, { local: offlineFor(target)?.path ?? null })}
          >
            <Icon name="play" size={18} />
            {resume
              ? `Resume episode ${resume.episode.number} · ${formatTime(resume.position_seconds)}`
              : `Play${target ? ` episode ${target.number}` : ''}`}
          </button>
          <button className="btn ghost" onClick={() => void store.toggleWatchlist(anime)}>
            <Icon name={inList ? 'check' : 'add'} size={18} />
            {inList ? 'In My List' : 'Add to My List'}
          </button>
        </div>
        {anime.synopsis && <p className="synopsis">{anime.synopsis}</p>}
        {anime.genres.length > 0 && <p className="genres">{anime.genres.join('  ·  ')}</p>}
        <div className="episodes">
          <h2>Episodes</h2>
          <p className="muted small" style={{ marginTop: 2 }}>
            Choose audio before playback when several languages are available. Episodes marked as available offline
            play without network.
          </p>
          {detail.loading && <Loading label="Loading episodes…" />}
          {detail.error && (
            <ErrorBlock title="Couldn't refresh episodes" hint={detail.error} onRetry={() => void store.open(anime)} />
          )}
          <div style={{ marginTop: 10 }}>
            {detail.episodes.map((episode) => {
              const watched = detail.watched.includes(episode.number);
              const offline = offlineFor(episode);
              const queued = state.downloads.queued.some(
                (item) => same(item.anime, anime) && item.episode.id === episode.id,
              );
              const active =
                state.downloads.active &&
                same(state.downloads.active.anime, anime) &&
                state.downloads.active.episode.id === episode.id;
              return (
                <div className={`episode ${watched ? 'watched' : ''}`} key={episode.id}>
                  <button className="number" title="Play" onClick={() => void store.play(anime, episode, { local: offline?.path ?? null })}>
                    {episode.number}
                  </button>
                  <button
                    className="name"
                    onClick={() => void store.play(anime, episode, { local: offline?.path ?? null })}
                  >
                    <strong>{episodeLabel(episode)}</strong>
                    <span>
                      {watched
                        ? 'Watched'
                        : offline
                          ? 'Available offline'
                          : `${providerLabel(anime.provider)} • ${audioLabel(anime)}`}
                    </span>
                  </button>
                  <div className="actions">
                    <button
                      className={`btn icon quiet ${watched ? 'on' : ''}`}
                      title={watched ? `Mark episode ${episode.number} unwatched` : `Mark episode ${episode.number} watched`}
                      onClick={() => void store.markWatched(anime, episode, !watched)}
                    >
                      <Icon name={watched ? 'checkCircle' : 'circle'} />
                    </button>
                    <button
                      className="btn icon quiet"
                      title={
                        offline
                          ? 'Already downloaded'
                          : active || queued
                            ? 'Download in progress'
                            : `Download episode ${episode.number}`
                      }
                      disabled={!!offline || !!active || !!queued}
                      onClick={() => void store.download(anime, episode)}
                    >
                      <Icon name={offline ? 'done' : 'download'} />
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}

function same(a: Anime | null | undefined, b: Anime | null | undefined): boolean {
  return !!a && !!b && a.provider === b.provider && a.id === b.id;
}
