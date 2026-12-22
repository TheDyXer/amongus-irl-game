import { CrewBot } from '../../../components/CrewBot';
import { useT } from '../../../i18n';
import { Sheet } from './Sheet';

const RULES = [
  ['print.rule1_lead', 'print.rule1'],
  ['print.rule2_lead', 'print.rule2'],
  ['print.rule3_lead', 'print.rule3'],
  ['print.rule4_lead', 'print.rule4'],
  ['print.rule5_lead', 'print.rule5'],
  ['print.rule6_lead', 'print.rule6'],
  ['print.rule7_lead', 'print.rule7'],
  ['print.rule8_lead', 'print.rule8'],
  ['print.rule9_lead', 'print.rule9'],
] as const;

/** /gm/print/rules: one page for the wall. */
export default function RulesSheet() {
  const t = useT();
  return (
    <Sheet>
      <section className="print-page is-rules">
        <header className="print-rules-head">
          <CrewBot color="#ffffff" shadow="#d9dde3" size={70} />
          <div>
            <h1 className="font-splash">{t('print.rules_title')}</h1>
            <span className="print-cond">{t('common.app_name')}</span>
          </div>
        </header>
        <ol className="print-rules">
          {RULES.map(([lead, rest]) => (
            <li key={lead}>
              <span>
                <strong>{t(lead)}</strong> {t(rest)}
              </span>
            </li>
          ))}
        </ol>
        <p className="print-rules-foot print-cond">{t('print.rules_foot')}</p>
      </section>
    </Sheet>
  );
}
