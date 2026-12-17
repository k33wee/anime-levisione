import { useEffect, useState, type InputHTMLAttributes } from 'react';
import type { Store } from '../store';
import { Chip, Dialog, Icon } from './ui';
import { AUDIO_LANGUAGES, type AppSettings, type AudioPrompt, type Release } from '../bridge/types';

type Patch = Partial<AppSettings>;

export function AudioPromptDialog({ store, prompt }: { store: Store; prompt: AudioPrompt }) {
  const playback = prompt.target === 'playback';
  return (
    <Dialog
      title="Choose audio"
      onDismiss={() => void store.answerAudio(null)}
      footer={
        <>
          <div className="spacer" />
          <button className="btn ghost" onClick={() => void store.answerAudio(null)}>
            {playback ? 'Cancel playback' : 'Cancel download'}
          </button>
        </>
      }
    >
      <p>Pick the language you want to hear. The choice is remembered for the next episodes.</p>
      <div className="list">
        {prompt.tracks.map((track, index) => (
          <button key={`${track.language ?? ''}-${track.index}-${index}`} onClick={() => void store.answerAudio(index)}>
            <span className="accent">
              <Icon name="audio" />
            </span>
            {track.label}
          </button>
        ))}
      </div>
    </Dialog>
  );
}

export function UpdateDialog({ store, update, version }: { store: Store; update: Release; version: string }) {
  return (
    <Dialog
      title="A new version is available"
      onDismiss={() => void store.dismissUpdate()}
      footer={
        <>
          <button className="btn ghost" onClick={() => void store.dismissUpdate()}>
            Later
          </button>
          <button className="btn" onClick={() => void store.openRelease()}>
            <Icon name="link" size={16} /> Update
          </button>
        </>
      }
    >
      <p>
        Version {update.version} is available. You have {version || 'an unknown version'} installed.
      </p>
    </Dialog>
  );
}

export function LoginDialog({ store, busy, onClose }: { store: Store; busy: boolean; onClose: () => void }) {
  const [token, setToken] = useState('');
  const [chatId, setChatId] = useState('');
  const submit = () => {
    if (!token.trim()) return;
    void store.login(token.trim(), chatId.trim());
    setToken('');
  };
  return (
    <Dialog
      title="Connect your Telegram bot"
      onDismiss={() => onClose()}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn" onClick={submit} disabled={!token.trim() || busy}>
            Connect
          </button>
        </>
      }
    >
      <p>
        Paste your dedicated @BotFather token (use the same token on every device). Send /start to your
        bot first if leaving Chat ID blank.
      </p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        <input
          type="password"
          placeholder="Bot token"
          value={token}
          onChange={(event) => setToken(event.target.value.slice(0, 4096))}
          autoFocus
        />
        <input
          placeholder="Private Chat ID (optional)"
          inputMode="numeric"
          value={chatId}
          onChange={(event) => setChatId(event.target.value.replace(/\D/g, '').slice(0, 20))}
        />
      </form>
    </Dialog>
  );
}

export function MirrorsDialog({ store, settings, onClose }: { store: Store; settings: AppSettings; onClose: () => void }) {
  const [world, setWorld] = useState(settings.animeworld_url);
  const [unity, setUnity] = useState(settings.animeunity_url);
  const [community, setCommunity] = useState(settings.streamingcommunity_url);
  const save = () => {
    void store.saveSettings({
      animeworld_url: world.trim(),
      animeunity_url: unity.trim(),
      streamingcommunity_url: community.trim(),
    });
    onClose();
  };
  return (
    <Dialog
      title="Provider mirrors"
      onDismiss={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button className="btn" onClick={save}>
            Save
          </button>
        </>
      }
    >
      <p>HTTPS URLs only. Domain healing remains automatic.</p>
      <div className="fields">
        <div className="field">
          <label>AnimeWorld</label>
          <input value={world} onChange={(event) => setWorld(event.target.value)} spellCheck={false} />
        </div>
        <div className="field">
          <label>AnimeUnity</label>
          <input value={unity} onChange={(event) => setUnity(event.target.value)} spellCheck={false} />
        </div>
        <div className="field">
          <label>StreamingCommunity</label>
          <input value={community} onChange={(event) => setCommunity(event.target.value)} spellCheck={false} />
        </div>
      </div>
    </Dialog>
  );
}

export function ExportDialog({ store, onClose }: { store: Store; onClose: () => void }) {
  return (
    <Dialog
      title="Export diagnostic logs?"
      onDismiss={onClose}
      footer={
        <>
          <button className="btn ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            className="btn"
            onClick={() => {
              onClose();
              void store.exportDiagnostics();
            }}
          >
            Choose where to save
          </button>
        </>
      }
    >
      <p>
        Includes app/OS version, event timestamps, provider names, network error codes and player
        timings. No library data, URLs or Telegram tokens. Nothing is sent automatically.
      </p>
    </Dialog>
  );
}

/** Preferred-audio chips shared by Settings and the detail downloads. */
export function AudioLanguageChips({ value, onPick, small }: { value: string | null; onPick: (code: string | null) => void; small?: boolean }) {
  return (
    <div className="chips">
      <Chip active={value === null} onClick={() => onPick(null)} small={small}>
        Ask every time
      </Chip>
      {AUDIO_LANGUAGES.map((language) => (
        <Chip key={language.code} active={value === language.code} onClick={() => onPick(language.code)} small={small}>
          {language.label}
        </Chip>
      ))}
    </div>
  );
}


/** Text field that commits on blur or Enter instead of on every keystroke. */
export function CommitInput({
  value,
  onCommit,
  ...rest
}: Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'> & {
  value: string;
  onCommit: (value: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const commit = () => {
    if (draft !== value) onCommit(draft);
  };
  return (
    <input
      {...rest}
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === 'Enter') {
          commit();
          (event.target as HTMLInputElement).blur();
        }
      }}
    />
  );
}

export type { Patch };
