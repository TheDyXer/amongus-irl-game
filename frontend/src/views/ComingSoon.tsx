import type { ReactNode } from 'react';
import { Button } from '../components/Button';
import { CrewBot } from '../components/CrewBot';
import { Plate } from '../components/Plate';
import { useT } from '../i18n';
import './pairing.css';

export type Soon = 'player' | 'badge' | 'task' | 'comms' | 'emergency' | 'missing';

/** A full-screen message on the backdrop (reserved pages, "opened elsewhere", loading). */
export function Splash({ title, text, children }: { title: string; text?: string; children?: ReactNode }) {
  return (
    <main className="splash backdrop">
      <div className="splash-body">
        <div className="splash-crew">
          <CrewBot color="#2CC7C0" shadow="#178A86" size={160} />
        </div>
        <h1 className="splash-title outlined">{title}</h1>
        {text && <p className="splash-text">{text}</p>}
        {children}
      </div>
    </main>
  );
}

/** Close code 4409: a newer connection of the same screen or GM session took over. */
export function OpenedElsewhere() {
  const t = useT();
  return (
    <Splash title={t('common.opened_elsewhere')} text={t('common.opened_elsewhere_hint')}>
      <Button tone="primary" size="l" onClick={() => location.reload()}>
        {t('common.reload')}
      </Button>
    </Splash>
  );
}

export default function ComingSoon({ what, name }: { what: Soon; name?: string }) {
  const t = useT();
  return (
    <Splash title={t(what === 'missing' ? 'pairing.missing_title' : 'common.coming_soon')} text={t(`pairing.soon_${what}`)}>
      {name && (
        <Plate>
          <span className="splash-name">{name}</span>
        </Plate>
      )}
    </Splash>
  );
}
