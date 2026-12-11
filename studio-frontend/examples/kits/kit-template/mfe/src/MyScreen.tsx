/**
 * Project › My kit: the kit's one screen. It reads the open project and the
 * person's language from the shell's shared properties, as any kit screen
 * does. Replace it with the kit's own.
 */

import type { ChildMfeBridge } from '@gears-frontx/react';
import { useSharedProperty, FRONTX_SHARED_PROPERTY_LANGUAGE } from '@gears-frontx/react';
import { Card, CardContent, CardHeader, CardTitle } from '@gears-frontx/ui-kit';
import { STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT } from '@constructor-studio/mfe-shared';

const TEXT = {
  en: {
    title: 'My kit',
    body: 'This tab comes from the kit’s own bundle, loaded when the kit was installed.',
    project: 'Project',
    none: 'none',
  },
  ru: {
    title: 'Мой кит',
    body: 'Эта вкладка — бандл кита, загруженный после его установки.',
    project: 'Проект',
    none: 'нет',
  },
} as const;

export function MyScreen({ bridge }: { bridge: ChildMfeBridge }) {
  const language = useSharedProperty(FRONTX_SHARED_PROPERTY_LANGUAGE, { bridge });
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT, { bridge });
  const t = language === 'ru' ? TEXT.ru : TEXT.en;
  return (
    <div style={{ padding: 'var(--space-6, 24px)' }} data-my-kit>
      <Card>
        <CardHeader>
          <CardTitle>{t.title}</CardTitle>
        </CardHeader>
        <CardContent>
          <p>{t.body}</p>
          <p style={{ color: 'var(--muted-foreground)' }}>
            {t.project}: {typeof project === 'string' && project ? project : t.none}
          </p>
        </CardContent>
      </Card>
    </div>
  );
}
