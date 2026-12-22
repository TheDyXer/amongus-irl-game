import type { LobbyOverlay } from '../api/types';
import { CrewBot, OutlinedText, Qr } from '../components';
import { cx } from '../components/cx';
import { useT } from '../i18n';
import { COLORS } from '../theme/colors';
import { joinAddress } from './screens';
import './screens.css';

/** The TV before a game (design/mockups/Spectator.dc.html): how to join, and who is in. */
export default function SpectatorLobby({ lobby, lowMotion }: { lobby: LobbyOverlay; lowMotion: boolean }) {
  const t = useT();
  const { join_url, join_code, players, max_players, saboteurs } = lobby;
  return (
    <main className={cx('tv', 'tv-lobby', 'backdrop', lowMotion && 'tv--still')}>
      <div className="tv__stage">
        <div className="tv-lobby__join">
          <OutlinedText as="h1" className="tv-lobby__title">{t('tv.lobby')}</OutlinedText>
          <p className="tv-lobby__scan">{t('tv.scan_to_join')}</p>
          <Qr text={join_url} label={t('tv.join_qr')} className="tv-lobby__qr" />
          <p className="tv-lobby__address">{joinAddress(join_url)}</p>
          <p className="tv-lobby__hint">{t('tv.join_hint', { code: join_code })}</p>
        </div>
        <section className="tv-lobby__crew">
          <div className="tv-lobby__head">
            <h2 className="tv-lobby__heading">{t('tv.crew')}</h2>
            <span className="tv-lobby__count">{t('tv.joined', { count: players.length, max: max_players })}</span>
          </div>
          <ul className={cx('tv-lobby__players', players.length > 8 && 'tv-lobby__players--many')}>
            {players.map(({ id, name, color }, i) => (
              <li key={id} className="tv-lobby__player">
                <span className="tv-bot tv-lobby__bot" style={{ animationDelay: `${-0.8 * (i % 4)}s` }}>
                  <CrewBot color={COLORS[color].body} shadow={COLORS[color].shadow} />
                </span>
                <span className="tv-name">{name}</span>
              </li>
            ))}
          </ul>
          <p className="tv-lobby__spots">{t('tv.spots_left', { count: Math.max(0, max_players - players.length) })}</p>
        </section>
        <p className="tv-lobby__waiting">
          <span>{t('tv.waiting')}</span>
          <span aria-hidden="true" className="tv-lobby__dot" />
          <span>{t('tv.saboteurs_this_round', { count: saboteurs })}</span>
        </p>
      </div>
    </main>
  );
}
