import type { Anime, ResumePoint } from '../bridge/types';
import { formatTime } from '../bridge/types';
import { EmptyBlock, Icon, Poster, PosterCard, SectionHeading } from '../components/ui';
import type { Store, State } from '../store';

export function Library({ store, state }: { store: Store; state: State }) {
  const library = state.library;
  const empty = !library || (library.watchlist.length === 0 && library.history.length === 0);
  return (
    <div className="content-inner">
      <SectionHeading title="Your corner of the catalogue" subtitle="Watchlist, progress, and every world you've visited." />
      {empty && (
        <EmptyBlock
          title="Make it yours"
          hint="Add a title to My List or start an episode. It'll be here when you come back."
        />
      )}
      {library && library.resume.length > 0 && (
        <section className="section">
          <SectionHeading title="Continue watching" subtitle="Pick up where you left off" />
          <div className="rail wide">
            {library.resume.map((point) => (
              <ContinueCard
                key={`${point.anime.provider}:${point.anime.id}:${point.episode.id}`}
                point={point}
                onPlay={() => void store.play(point.anime, point.episode)}
              />
            ))}
          </div>
        </section>
      )}
      {library && library.watchlist.length > 0 && (
        <section className="section">
          <SectionHeading title="My List" subtitle="Click a title to see its episodes" />
          <div className="rail">
            {library.watchlist.map((anime) => (
              <PosterCard key={key(anime)} anime={anime} onOpen={(item) => void store.open(item)} />
            ))}
          </div>
        </section>
      )}
      {library && library.history.length > 0 && (
        <section className="section">
          <SectionHeading title="Recently watched" subtitle="Your viewing history" />
          <div className="rail">
            {library.history.map((anime) => (
              <PosterCard key={key(anime)} anime={anime} onOpen={(item) => void store.open(item)} />
            ))}
          </div>
        </section>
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

function key(anime: Anime): string {
  return `${anime.provider}:${anime.id}`;
}
