import { providerLabel } from '../bridge/types';
import type { Store, State } from '../store';
import { Icon, Poster } from './ui';

/** Bottom bar while an episode plays in mpv/VLC, or when playback failed. */
export function NowPlaying({ store, state }: { store: Store; state: State }) {
  const playback = state.playback;
  if (!playback) return null;
  const failed = playback.status === 'ended' && !!playback.error;
  const finished = playback.status === 'ended' && !playback.error;
  const ratio = playback.duration > 0 ? Math.min(1, playback.seconds / playback.duration) : 0;
  const index = playback.sequence.findIndex((episode) => episode.id === playback.episode.id);
  const previous = index > 0 ? playback.sequence[index - 1] : null;
  const next = index >= 0 ? playback.sequence[index + 1] : null;
  const offline = playback.status === 'resolving';
  const status = failed
    ? playback.error ?? 'Playback failed'
    : finished
      ? 'Episode finished'
      : offline
        ? 'Resolving stream…'
        : `${playback.audio ? `${playback.audio} · ` : ''}${providerLabel(playback.anime.provider)}`;
  return (
    <div className={`now-playing ${failed ? 'error' : ''}`}>
      <Poster anime={playback.anime} />
      <div className="text">
        <strong>
          {playback.anime.title} · Episode {playback.episode.number}
        </strong>
        <span className={failed ? '' : undefined}>{status}</span>
      </div>
      {failed ? (
        <>
          <button className="btn ghost sm" onClick={() => void store.play(playback.anime, playback.episode, { sequence: playback.sequence })}>
            <Icon name="replay" size={15} /> Retry
          </button>
          <button className="btn quiet" onClick={() => store.dismissPlayback()} title="Dismiss">
            <Icon name="close" />
          </button>
        </>
      ) : (
        <>
          <span className="muted small code">
            {Math.floor(playback.seconds / 60)}:{String(Math.floor(playback.seconds % 60)).padStart(2, '0')} /{' '}
            {Math.floor(playback.duration / 60)}:{String(Math.floor(playback.duration % 60)).padStart(2, '0')}
          </span>
          <div className="progress">
            <i style={{ width: `${ratio * 100}%` }} />
          </div>
          <button
            className="btn icon quiet"
            title="Previous episode"
            disabled={!previous || finished}
            onClick={() => previous && void store.play(playback.anime, previous, { sequence: playback.sequence })}
          >
            <Icon name="previous" />
          </button>
          <button
            className="btn icon quiet"
            title="Restart episode"
            disabled={finished}
            onClick={() => void store.play(playback.anime, playback.episode, { sequence: playback.sequence, restart: true })}
          >
            <Icon name="replay" />
          </button>
          <button
            className="btn icon quiet"
            title="Choose audio language"
            disabled={finished}
            onClick={() => void store.play(playback.anime, playback.episode, { sequence: playback.sequence, chooseAudio: true })}
          >
            <Icon name="audio" />
          </button>
          <button
            className="btn icon quiet"
            title="Next episode"
            disabled={!next}
            onClick={() => next && void store.play(playback.anime, next, { sequence: playback.sequence })}
          >
            <Icon name="next" />
          </button>
          <button className="btn ghost sm" onClick={() => void store.stopPlayback()} title="Stop playback and save progress">
            <Icon name="stop" size={15} /> Stop
          </button>
        </>
      )}
    </div>
  );
}
