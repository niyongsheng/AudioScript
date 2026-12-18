import { useState } from 'react'
import { useI18n } from '@/shared/i18n'
import { Page } from '@/ui/Page'
import { Segmented, type SegmentedOption } from '@/ui/Segmented'
import { GlossaryDictionary } from './GlossaryDictionary'
import { VoiceprintDictionary } from './VoiceprintDictionary'

type DictionaryTab = 'glossary' | 'voiceprints'

export function DictionaryPage() {
  const { t } = useI18n()
  const [tab, setTab] = useState<DictionaryTab>('glossary')
  const options: SegmentedOption<DictionaryTab>[] = [
    { value: 'glossary', label: t('dictionary.tabGlossary'), icon: 'book' },
    { value: 'voiceprints', label: t('dictionary.tabVoiceprints'), icon: 'voices' },
  ]
  return (
    <Page
      title={t('dictionary.title')}
      fluid
      actions={<Segmented label={t('dictionary.viewSwitch')} value={tab} options={options} onChange={setTab} />}
    >
      {tab === 'glossary' ? <GlossaryDictionary /> : <VoiceprintDictionary />}
    </Page>
  )
}
