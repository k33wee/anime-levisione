import { useState } from 'react';
import type { AppSettings } from '../bridge/types';
import { Switch } from '../components/ui';
import { AudioLanguageChips, CommitInput, ExportDialog, LoginDialog, MirrorsDialog } from '../components/Dialogs';
import type { Store, State } from '../store';

export function Settings({ store, state }: { store: Store; state: State }) {
  const [login, setLogin] = useState(false);
  const [mirrors, setMirrors] = useState(false);
  const [exporting, setExporting] = useState(false);
  const settings = state.settings;
  const info = state.info;
  const save = (patch: Partial<AppSettings>) => void store.saveSettings(patch);
  const privateMode = settings?.private_mode ?? true;
  const connected = state.user !== '';
  return (
    <div className="content-inner settings">
      <h1>Your experience, your rules.</h1>

      <div className="setting-group">
        <h2>Playback</h2>
        <Toggle
          title="Autoplay next episode"
          hint="Start the next episode when one ends (mpv reports the end of the stream)."
          on={settings?.autoplay_next ?? false}
          disabled={!settings}
          onChange={(value) => save({ autoplay_next: value })}
        />
        <div className="setting">
          <div className="text">
            <strong>Preferred audio</strong>
            <span>Auto-selected when available. You can still pick another track before playing.</span>
            <div style={{ marginTop: 10 }}>
              <AudioLanguageChips value={settings?.preferred_audio ?? null} onPick={(code) => save({ preferred_audio: code })} small />
            </div>
          </div>
        </div>
        <div className="setting">
          <div className="field">
            <label htmlFor="player">Player executable (mpv recommended, VLC fallback)</label>
            <CommitInput
              id="player"
              className="code"
              value={settings?.player ?? ''}
              disabled={!settings}
              spellCheck={false}
              onCommit={(value) => save({ player: value })}
            />
          </div>
          {info?.mpv_path && settings && !settings.player.toLowerCase().includes('mpv') && (
            <div className="text" style={{ marginTop: 10 }}>
              <strong>mpv is installed on this computer</strong>
              <span>
                With VLC, StreamingCommunity streams need several seconds to start (VLC probes every
                subtitle track) and pause/resume lags; playback progress is also not reported. mpv starts
                faster, pauses instantly and enables resume and autoplay-next.
              </span>
              <div className="row" style={{ marginTop: 10 }}>
                <button className="btn sm" onClick={() => save({ player: info.mpv_path ?? 'mpv' })}>
                  Use mpv
                </button>
              </div>
            </div>
          )}
        </div>
        <div className="setting">
          <div className="field">
            <label htmlFor="download-dir">Download folder (needs ffmpeg)</label>
            <CommitInput
              id="download-dir"
              className="code"
              value={settings?.download_dir ?? ''}
              disabled={!settings}
              spellCheck={false}
              onCommit={(value) => save({ download_dir: value })}
            />
          </div>
        </div>
        <div className="setting">
          <div className="text">
            <strong>Provider mirrors</strong>
            <span>HTTPS URLs only. Domain healing remains automatic.</span>
          </div>
          <button className="btn ghost sm" disabled={!settings} onClick={() => setMirrors(true)}>
            Edit mirrors
          </button>
        </div>
      </div>

      <div className="setting-group">
        <h2>Privacy</h2>
        <Toggle
          title="Private viewing"
          hint="Don't record progress or searches and don't sync with Telegram."
          on={privateMode}
          disabled={!settings}
          onChange={(value) => save({ private_mode: value })}
        />
      </div>

      <div className="setting-group">
        <h2>Personal Telegram sync</h2>
        <div className="setting">
          <div className="text">
            {connected ? (
              <>
                <strong>{state.user}</strong>
                <span>Sync runs while the app is open. Keep the synced library document pinned in your bot chat.</span>
              </>
            ) : (
              <>
                <strong>Local only</strong>
                <span>
                  Use your own bot to sync My List, watched episodes and resume points. No app account or shared server.
                  Create a dedicated bot with @BotFather, open it and send /start, then paste the same bot token on every
                  device.
                </span>
              </>
            )}
            {state.accountBusy && <span className="small">Working…</span>}
          </div>
          {connected ? (
            <div className="row">
              <button className="btn sm" disabled={!store.canSync || state.accountBusy} onClick={() => void store.sync(false)}>
                Sync library
              </button>
              <button className="btn ghost sm" disabled={state.accountBusy} onClick={() => void store.logout()}>
                Disconnect
              </button>
            </div>
          ) : (
            <button className="btn sm" disabled={privateMode || !settings || state.accountBusy} onClick={() => setLogin(true)}>
              Connect Telegram bot
            </button>
          )}
        </div>
      </div>

      <div className="setting-group">
        <h2>Providers &amp; support</h2>
        <div className="setting">
          <div className="text">
            <strong>Check provider connectivity</strong>
            <span>Probes the live domain of every provider.</span>
            {state.diagnostics && (
              <div className="small code" style={{ marginTop: 8, color: 'var(--muted)' }}>
                {state.diagnostics.map((line) => (
                  <div key={line}>{line}</div>
                ))}
              </div>
            )}
          </div>
          <button className="btn ghost sm" disabled={state.diagnosticsBusy} onClick={() => void store.checkProviders()}>
            Check
          </button>
        </div>
        <div className="setting">
          <div className="text">
            <strong>Diagnostic logs</strong>
            <span>
              Local rotating logs (up to 1 MiB). No titles, viewing history, URLs or credentials. Nothing is sent
              automatically.
            </span>
          </div>
          <button className="btn ghost sm" disabled={!info || info.demo} onClick={() => setExporting(true)}>
            Export logs
          </button>
        </div>
      </div>

      <p className="muted small" style={{ padding: '0 4px 12px' }}>
        anime-levisione {info?.version} • GPL-3.0
        {info?.data_dir ? ` • library in ${info.data_dir}` : ''}
        <br />
        Downloads stay on this device. Optional Telegram sync stores a copy of lists and progress in your personal bot
        chat.
      </p>

      {login && <LoginDialog store={store} busy={state.accountBusy} onClose={() => setLogin(false)} />}
      {mirrors && settings && <MirrorsDialog store={store} settings={settings} onClose={() => setMirrors(false)} />}
      {exporting && <ExportDialog store={store} onClose={() => setExporting(false)} />}
    </div>
  );
}

function Toggle({
  title,
  hint,
  on,
  onChange,
  disabled,
}: {
  title: string;
  hint: string;
  on: boolean;
  onChange: (value: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <div className="setting">
      <div className="text">
        <strong>{title}</strong>
        <span>{hint}</span>
      </div>
      <Switch on={on} onChange={onChange} disabled={disabled} />
    </div>
  );
}
