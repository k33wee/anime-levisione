import { formatBytes, providerLabel } from '../bridge/types';
import { Dialog, EmptyBlock, Icon, Poster, SectionHeading } from '../components/ui';
import type { Store, State } from '../store';
import { useState } from 'react';
import type { OfflineEpisode } from '../bridge/types';

export function Downloads({ store, state }: { store: Store; state: State }) {
  const [removing, setRemoving] = useState<OfflineEpisode | null>(null);
  const { active, queued } = state.downloads;
  const total = active?.total ?? null;
  const ratio = active && total ? Math.min(1, active.bytes / total) : 0;
  return (
    <div className="content-inner">
      <SectionHeading
        title="Good stories. No signal needed."
        subtitle="Downloads are saved with ffmpeg under the folder shown in Settings."
      />
      <div className="row">
        <button className="btn ghost sm" onClick={() => void store.cancelDownload()} disabled={!active && queued.length === 0}>
          Cancel all
        </button>
        <button className="btn ghost sm" onClick={() => void store.refreshOffline()}>
          <Icon name="refresh" size={15} /> Rescan folder
        </button>
      </div>
      {active && (
        <div className="download" style={{ marginTop: 16 }}>
          <div className="head">
            <Icon name="download" />
            <strong>
              {active.anime.title} · Episode {active.episode.number}
            </strong>
            <span className="muted small">
              {formatBytes(active.bytes)}
              {total ? ` of ~${formatBytes(total)}` : ''}
              {active.speed ? ` · ${formatBytes(active.speed)}/s` : ''}
            </span>
          </div>
          <div className="progress">
            <i style={{ width: `${ratio * 100}%` }} />
          </div>
          <div className="status">
            {active.path ? `Saving to ${active.path}` : 'Resolving the stream and audio…'}
            {queued.length > 0 && ` · ${queued.length} more queued`}
          </div>
          {queued.map((item) => (
            <div key={`${item.anime.provider}:${item.anime.id}:${item.episode.id}`} className="status">
              Queued: {item.anime.title} · Episode {item.episode.number}
            </div>
          ))}
        </div>
      )}
      {!active && queued.length === 0 && (
        <div style={{ marginTop: 16 }}>
          <EmptyBlock
            title="Nothing downloading"
            hint="Open a title and press the download icon beside an episode. ffmpeg is required."
          />
        </div>
      )}
      <section className="section">
        <SectionHeading title="Available offline" subtitle={`${state.offline.length} episode${state.offline.length === 1 ? '' : 's'} on disk`} />
        {state.offline.length === 0 && (
          <EmptyBlock title="Nothing saved yet" hint="Downloaded episodes appear here and play without network access." />
        )}
        <div className="rail wide">
          {state.offline.map((entry) => (
            <div key={entry.path} className="continue-card offline-card" title={entry.path}>
              <button className="offline-main" onClick={() => void store.play(entry.anime, entry.episode, { local: entry.path })}>
                <div className="thumb">
                  <Poster anime={entry.anime} />
                  <span className="play">
                    <Icon name="play" size={40} />
                  </span>
                </div>
                <div className="body">
                  <strong>{entry.anime.title}</strong>
                  <span>
                    Episode {entry.episode.number} • {providerLabel(entry.anime.provider)}
                    {entry.episode.title ? ` • ${entry.episode.title}` : ''}
                  </span>
                </div>
              </button>
              <div className="row" style={{ padding: '0 12px 12px' }}>
                <button className="btn ghost sm" onClick={() => setRemoving(entry)}>
                  <Icon name="trash" size={14} /> Remove
                </button>
              </div>
            </div>
          ))}
        </div>
      </section>
      {removing && (
        <Dialog
          title="Remove saved episode?"
          onDismiss={() => setRemoving(null)}
          footer={
            <>
              <button className="btn ghost" onClick={() => setRemoving(null)}>
                Keep
              </button>
              <button
                className="btn"
                onClick={() => {
                  void store.removeOffline(removing);
                  setRemoving(null);
                }}
              >
                Remove
              </button>
            </>
          }
        >
          <p>
            Only episode {removing.episode.number} of {removing.anime.title} will be deleted from disk. Your progress
            and watchlist stay.
          </p>
        </Dialog>
      )}
    </div>
  );
}

