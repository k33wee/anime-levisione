import { useEffect, useState, type ReactNode } from 'react';
import type { Anime } from '../bridge/types';
import { animeKey, audioLabel, providerLabel } from '../bridge/types';

/** Inline icons: no icon library, consistent 20px stroke. */
export function Icon({ name, size = 20 }: { name: IconName; size?: number }) {
  const paths: Record<IconName, ReactNode> = {
    home: <path d="M3 11.5 12 4l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z" />,
    search: (
      <>
        <circle cx="11" cy="11" r="6.5" />
        <path d="m20 20-4.3-4.3" />
      </>
    ),
    list: (
      <>
        <path d="M4 6h16M4 12h16M4 18h10" />
      </>
    ),
    download: (
      <>
        <path d="M12 4v11m0 0 4-4m-4 4-4-4" />
        <path d="M4 19h16" />
      </>
    ),
    settings: (
      <>
        <circle cx="12" cy="12" r="3" />
        <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" />
      </>
    ),
    play: <path d="M7 5v14l12-7z" fill="currentColor" stroke="none" />,
    pause: (
      <>
        <path d="M8 5v14M16 5v14" />
      </>
    ),
    stop: <rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" stroke="none" />,
    next: (
      <>
        <path d="m6 6 8 6-8 6z" fill="currentColor" stroke="none" />
        <path d="M18 6v12" />
      </>
    ),
    previous: (
      <>
        <path d="m18 6-8 6 8 6z" fill="currentColor" stroke="none" />
        <path d="M6 6v12" />
      </>
    ),
    replay: (
      <>
        <path d="M3 12a9 9 0 1 0 3-6.7" />
        <path d="M3 4v5h5" />
      </>
    ),
    audio: (
      <>
        <path d="M4 10v4h3l4 4V6L7 10z" fill="currentColor" stroke="none" />
        <path d="M15 9a4 4 0 0 1 0 6M17.5 6.5a8 8 0 0 1 0 11" />
      </>
    ),
    check: <path d="m5 12 5 5L20 7" />,
    add: <path d="M12 5v14M5 12h14" />,
    close: <path d="M6 6l12 12M18 6 6 18" />,
    back: <path d="M15 6l-6 6 6 6" />,
    refresh: (
      <>
        <path d="M21 12a9 9 0 1 1-3-6.7" />
        <path d="M21 4v5h-5" />
      </>
    ),
    checkCircle: (
      <>
        <circle cx="12" cy="12" r="9" />
        <path d="m8.5 12.5 2.5 2.5 5-5" />
      </>
    ),
    circle: <circle cx="12" cy="12" r="8.5" />,
    done: (
      <>
        <path d="M4 12.5 9.5 18 20 7" />
      </>
    ),
    link: (
      <>
        <path d="M10 14a4 4 0 0 0 6 0l3-3a4 4 0 0 0-6-6l-1 1" />
        <path d="M14 10a4 4 0 0 0-6 0l-3 3a4 4 0 0 0 6 6l1-1" />
      </>
    ),
    eyeOff: (
      <>
        <path d="M3 3l18 18" />
        <path d="M10.6 5.2A10 10 0 0 1 12 5c6 0 9 7 9 7a15 15 0 0 1-3.2 4M6.6 6.6A15 15 0 0 0 3 12s3 7 9 7a9.7 9.7 0 0 0 4.3-1" />
      </>
    ),
    trash: (
      <>
        <path d="M4 7h16M10 11v6M14 11v6" />
        <path d="M6 7l1 13h10l1-13M9 7V4h6v3" />
      </>
    ),
    save: (
      <>
        <path d="M12 4v11m0 0 4-4m-4 4-4-4" />
        <path d="M4 19h16" />
      </>
    ),
  };
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.9}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      style={{ flexShrink: 0 }}
    >
      {paths[name]}
    </svg>
  );
}
export type IconName =
  | 'home'
  | 'search'
  | 'list'
  | 'download'
  | 'settings'
  | 'play'
  | 'pause'
  | 'stop'
  | 'next'
  | 'previous'
  | 'replay'
  | 'audio'
  | 'check'
  | 'add'
  | 'close'
  | 'back'
  | 'refresh'
  | 'checkCircle'
  | 'circle'
  | 'done'
  | 'link'
  | 'eyeOff'
  | 'trash'
  | 'save';

/** Cover art with a gradient-and-initial fallback when it is missing or fails to load. */
export function Poster({ anime, className = '' }: { anime: Anime; className?: string }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [anime.cover_url]);
  return (
    <div className={`poster ${className}`}>
      <span className="initial">{anime.title.charAt(0).toUpperCase()}</span>
      {anime.cover_url && !failed && (
        <img
          src={anime.cover_url}
          alt=""
          loading="lazy"
          referrerPolicy="no-referrer"
          onError={() => setFailed(true)}
        />
      )}
    </div>
  );
}

export function PosterCard({ anime, onOpen }: { anime: Anime; onOpen: (anime: Anime) => void }) {
  const sub = [anime.year, anime.kind].filter(Boolean).join(' • ') || providerLabel(anime.provider);
  return (
    <button className="card" onClick={() => onOpen(anime)} title={anime.title}>
      <span className="cover">
        <Poster anime={anime} />
        <span className="badge">{audioLabel(anime)}</span>
      </span>
      <div className="title">{anime.title}</div>
      <div className="sub">{sub}</div>
    </button>
  );
}

export function SectionHeading({ title, subtitle, right }: { title: string; subtitle?: string; right?: ReactNode }) {
  return (
    <div className="section-heading row between">
      <div>
        <h2>{title}</h2>
        {subtitle && <p>{subtitle}</p>}
      </div>
      {right}
    </div>
  );
}

export function Chip({
  active,
  onClick,
  children,
  small,
}: {
  active?: boolean;
  onClick?: () => void;
  children: ReactNode;
  small?: boolean;
}) {
  return (
    <button className={`chip ${active ? 'active' : ''} ${small ? 'sm' : ''}`} onClick={onClick}>
      {children}
    </button>
  );
}

export function Switch({ on, onChange, disabled }: { on: boolean; onChange: (value: boolean) => void; disabled?: boolean }) {
  return (
    <button
      className={`switch ${on ? 'on' : ''}`}
      role="switch"
      aria-checked={on}
      disabled={disabled}
      onClick={() => onChange(!on)}
    />
  );
}

export function Dialog({
  title,
  onDismiss,
  children,
  footer,
  wide,
}: {
  title: ReactNode;
  onDismiss?: () => void;
  children: ReactNode;
  footer?: ReactNode;
  wide?: boolean;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && onDismiss) onDismiss();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onDismiss]);
  return (
    <div className="backdrop" onMouseDown={(event) => event.target === event.currentTarget && onDismiss?.()}>
      <div className={`dialog ${wide ? 'wide' : ''}`} role="dialog" aria-modal="true">
        <h2>{title}</h2>
        <div className="body">{children}</div>
        {footer && <div className="footer">{footer}</div>}
      </div>
    </div>
  );
}

export function Loading({ label }: { label: string }) {
  return (
    <div className="loading">
      <span className="spinner" /> {label}
    </div>
  );
}

export function EmptyBlock({ title, hint }: { title: string; hint: string }) {
  return (
    <div className="block">
      <h3>{title}</h3>
      <p>{hint}</p>
    </div>
  );
}

export function ErrorBlock({ title, hint, onRetry }: { title: string; hint: string; onRetry: () => void }) {
  return (
    <div className="block error">
      <h3>{title}</h3>
      <p>{hint.slice(0, 350)}</p>
      <button className="btn ghost sm" onClick={onRetry}>
        Try again
      </button>
    </div>
  );
}

export function key(anime: Anime): string {
  return animeKey(anime);
}
