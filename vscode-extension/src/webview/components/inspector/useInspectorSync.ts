import { useEffect, useRef } from 'react';
import { getVsCodeApi } from '../../vscodeApi';
import type { InspectorContextEnvelope } from './inspectorContext';

/**
 * Shared bidirectional sync hook between any active GraphPanel view and the
 * VS Code contextual Inspector sidebar (`GraphInspectorViewProvider`).
 *
 * - Pushes `SYNC_INSPECTOR_STATE` whenever `state` changes.
 * - Replies to `REQUEST_INSPECTOR_SYNC` (tab focus / sidebar reopen) with the latest snapshot.
 * - Routes incoming `INSPECTOR_ACTION` messages to `onAction`.
 */
export function useInspectorSync<TState extends InspectorContextEnvelope, TAction>(
  state: TState | null,
  onAction: (action: TAction) => void
): void {
  const latestStateRef = useRef<TState | null>(state);
  const latestOnActionRef = useRef(onAction);
  latestStateRef.current = state;
  latestOnActionRef.current = onAction;

  useEffect(() => {
    if (!state) return;
    getVsCodeApi()?.postMessage({
      type: 'SYNC_INSPECTOR_STATE',
      state,
    });
  }, [state]);

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (!msg) return;
      if (msg.type === 'REQUEST_INSPECTOR_SYNC') {
        if (latestStateRef.current) {
          getVsCodeApi()?.postMessage({
            type: 'SYNC_INSPECTOR_STATE',
            state: latestStateRef.current,
          });
        }
      } else if (msg.type === 'INSPECTOR_ACTION' && msg.action) {
        latestOnActionRef.current(msg.action as TAction);
      }
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, []);
}

export function focusInspectorSidebar(preserveFocus = true): void {
  getVsCodeApi()?.postMessage({
    type: 'FOCUS_INSPECTOR_VIEW',
    preserveFocus,
  });
}
