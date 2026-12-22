import { useEffect, useState } from 'react';
import { send } from '../../api/state';
import type { GameSettings, GameSettingsPatch, GmGame } from '../../api/types';
import { Panel } from '../../components/Panel';
import { Toggle } from '../../components/Toggle';
import { useT } from '../../i18n';
import { SETTING_RANGES, tapSettings, type NumberSetting } from './logic';
import './live.css';

const ANSWER_WAIT_MS = 1500;

type Row = { key: NumberSetting; label: string; step: number; seconds: boolean } | { key: 'reveal_role' | 'anonymous_votes'; label: string };

// `tasks_per_player` does nothing before Phase 3, so it has no row yet.
const ROWS: Row[] = [
  { key: 'saboteurs', label: 'gm.set_saboteurs', step: 1, seconds: false },
  { key: 'kill_cooldown_s', label: 'gm.set_kill_cooldown', step: 5, seconds: true },
  { key: 'kill_delay_min_s', label: 'gm.set_kill_delay_min', step: 5, seconds: true },
  { key: 'kill_delay_max_s', label: 'gm.set_kill_delay_max', step: 5, seconds: true },
  { key: 'emergency_meetings', label: 'gm.set_meetings', step: 1, seconds: false },
  { key: 'emergency_cooldown_s', label: 'gm.set_emergency_cooldown', step: 5, seconds: true },
  { key: 'gather_s', label: 'gm.set_gather', step: 5, seconds: true },
  { key: 'discussion_s', label: 'gm.set_discussion', step: 15, seconds: true },
  { key: 'voting_s', label: 'gm.set_voting', step: 15, seconds: true },
  { key: 'reveal_role', label: 'gm.set_reveal_role' },
  { key: 'anonymous_votes', label: 'gm.set_anonymous_votes' },
  { key: 'sabotage_cooldown_s', label: 'gm.set_sabotage_cooldown', step: 5, seconds: true },
];

/** GAME SETTINGS: every tap goes to the server at once. */
export default function GameSettingsPanel({ game }: { game: GmGame }) {
  const t = useT();
  // What was sent, shown until the server's answer is here; a refused change falls back.
  const [draft, setDraft] = useState<GameSettingsPatch | null>(null);
  useEffect(() => {
    if (!draft) return;
    const id = setTimeout(() => setDraft(null), ANSWER_WAIT_MS);
    return () => clearTimeout(id);
  }, [draft]);

  const shown = { ...game.settings, ...draft } as GameSettings;
  const locked = game.phase !== 'lobby';
  const change = (tapped: Partial<GameSettings>) => {
    const patch = tapSettings(game.settings, draft, tapped);
    if (Object.keys(patch).length === 0) return;
    setDraft({ ...draft, ...patch });
    send({ type: 'set_game_settings', ...patch });
  };

  return (
    <Panel title={t('gm.game_settings')}>
      <div className="live-sets">
        {ROWS.map((row) => {
          if (!('step' in row)) {
            return (
              <Toggle
                key={row.key}
                className="live-set"
                label={t(row.label)}
                checked={shown[row.key]}
                disabled={locked}
                onChange={(on) => change({ [row.key]: on })}
              />
            );
          }
          const value = shown[row.key];
          const [min, max] = SETTING_RANGES[row.key];
          const auto = row.key === 'saboteurs' && value === 0;
          return (
            <Stepper
              key={row.key}
              label={t(row.label)}
              text={auto ? t('gm.set_auto') : row.seconds ? t('gm.set_seconds', { n: value }) : String(value)}
              value={value}
              min={row.key === 'kill_delay_max_s' ? shown.kill_delay_min_s : min}
              max={max}
              step={row.step}
              disabled={locked}
              onChange={(n) => change({ [row.key]: n })}
            />
          );
        })}
      </div>
      <p className="gm-meta">{t(locked ? 'gm.settings_locked' : 'gm.settings_note')}</p>
    </Panel>
  );
}

interface StepperProps {
  label: string;
  text: string;
  value: number;
  min: number;
  max: number;
  step: number;
  disabled: boolean;
  onChange: (value: number) => void;
}

function Stepper({ label, text, value, min, max, step, disabled, onChange }: StepperProps) {
  const t = useT();
  const button = (sign: '−' | '+', name: string, next: number, off: boolean) => (
    <button
      type="button"
      className="live-step"
      aria-label={name}
      disabled={disabled}
      aria-disabled={off} // not `disabled`: that would drop the focus at the limit
      onClick={() => off || onChange(Math.min(max, Math.max(min, next)))}
      onKeyDown={(e) => e.repeat && e.preventDefault()} // a held Enter would flood the socket
    >
      {sign}
    </button>
  );
  return (
    <div className="live-set" role="group" aria-label={label}>
      <span>{label}</span>
      <span className="live-stepper">
        {button('−', t('gm.set_less', { name: label }), value - step, value <= min)}
        <span className="live-value" aria-live="polite">
          {text}
        </span>
        {button('+', t('gm.set_more', { name: label }), value + step, value >= max)}
      </span>
    </div>
  );
}
