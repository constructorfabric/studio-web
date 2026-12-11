/**
 * The page a connection made by signing in comes back to (ADR-0049) — the
 * prototype's `SignInCallback` (`sign-in-connection.tsx` at 00828880).
 * Admin › Integrations sends the person to the provider's identity provider
 * with `/connections/oauth/callback` as the return address; this page hands
 * what came back to studio-connector, then returns to where the sign-in
 * started. It renders in place of the layout, so the router never reads the
 * address, and `AuthGate` leaves its `code` and `state` alone: they are the
 * connection's, not the portal's own sign-in.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import {
  ConnectorsApiService,
  SIGN_IN_CALLBACK_PATH,
  callbackParams,
  errorMessage,
  refusalText,
  takeSignInReturn,
  type CallbackParams,
  type ConnectionTestDto,
} from '@constructor-studio/mfe-shared';
import { useShellText } from '@/app/i18n/shellTranslations';

/** Stands for the account while the "connected" sentence is split around its bold name. */
const ACCOUNT = '\u0000';

/** Whether the address is the callback page. */
export function isConnectionSignInCallback(pathname: string = window.location.pathname): boolean {
  return pathname === SIGN_IN_CALLBACK_PATH;
}

/** A failure's reason; `null` when nothing came back, worded at render in the chosen language. */
type Outcome = { kind: 'working' } | { kind: 'done'; test: ConnectionTestDto } | { kind: 'failed'; reason: string | null };

// The code is single-use; read once, before anything can rewrite the address.
let arrived: CallbackParams | null = null;
function takeArrival(): CallbackParams {
  if (!arrived) {
    arrived = callbackParams(window.location.search);
    window.history.replaceState({}, document.title, SIGN_IN_CALLBACK_PATH);
  }
  return arrived;
}

/** A new page load, as far as the arrival goes: each test of the page is one. */
export function resetConnectionSignInArrivalForTests(): void {
  arrived = null;
}

export const ConnectionSignInCallback: React.FC = () => {
  const t = useShellText();
  const [params] = useState(takeArrival);
  const [back] = useState(takeSignInReturn);
  const [outcome, setOutcome] = useState<Outcome>(() =>
    params.kind === 'refused'
      ? { kind: 'failed', reason: params.reason }
      : params.kind === 'empty'
        ? { kind: 'failed', reason: null }
        : { kind: 'working' }
  );

  useEffect(() => {
    if (params.kind !== 'code') return;
    let live = true;
    apiRegistry
      .getService(ConnectorsApiService)
      .completeSignIn.fetch({ state: params.state, code: params.code })
      .then(
        (test) => live && setOutcome({ kind: 'done', test }),
        (e: unknown) => live && setOutcome({ kind: 'failed', reason: refusalText(e) ?? errorMessage(e) })
      );
    return () => {
      live = false;
    };
  }, [params]);

  useEffect(() => {
    if (outcome.kind !== 'done') return;
    const timer = window.setTimeout(() => window.location.assign(back), 1500);
    return () => window.clearTimeout(timer);
  }, [outcome, back]);

  const [connectedBefore, connectedAfter = ''] =
    outcome.kind === 'done'
      ? t('login_callback_done', { connection: outcome.test.connection.label, account: ACCOUNT }).split(ACCOUNT)
      : [''];

  return (
    <main className="flex h-full items-center justify-center p-6" data-connection-sign-in-callback>
      <div className="flex max-w-lg flex-col gap-3 rounded-lg border border-border p-6 text-sm">
        <h2 className="text-lg font-semibold">{t('login_callback_title')}</h2>
        {outcome.kind === 'working' && <p className="text-muted-foreground">{t('login_callback_working')}</p>}
        {outcome.kind === 'done' && (
          <p>
            {connectedBefore}
            <strong>{outcome.test.display_name ?? outcome.test.account}</strong>
            {connectedAfter}
          </p>
        )}
        {outcome.kind === 'failed' && (
          <p role="alert" className="text-destructive">
            {outcome.reason ?? t('login_callback_empty')}
          </p>
        )}
        <p>
          <a className="underline" href={back}>
            {t('login_callback_back')}
          </a>
        </p>
      </div>
    </main>
  );
};

ConnectionSignInCallback.displayName = 'ConnectionSignInCallback';
