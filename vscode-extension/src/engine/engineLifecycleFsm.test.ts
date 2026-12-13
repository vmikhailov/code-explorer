import test from 'node:test';
import assert from 'node:assert/strict';
import {
  EngineLifecycleFsm,
  EngineLifecycleState,
  isFatalEngineExit,
} from './engineLifecycleFsm';

test('EngineLifecycleFsm: happy path Idle -> Discovering -> Starting -> Ready -> Stopping -> Idle', () => {
  const fsm = new EngineLifecycleFsm();
  const transitions: Array<{ from: EngineLifecycleState; to: EngineLifecycleState }> = [];
  fsm.onStateChange((snap, prev) => {
    transitions.push({ from: prev, to: snap.state });
  });

  assert.equal(fsm.getState(), 'Idle');
  assert.equal(fsm.requestStart(), true);
  assert.equal(fsm.getState(), 'Discovering');

  // Duplicate requestStart while Discovering is a no-op
  assert.equal(fsm.requestStart(), false);

  assert.equal(fsm.onBinaryDiscovered('/usr/local/bin/ce'), true);
  assert.equal(fsm.getState(), 'Starting');
  assert.equal(fsm.getSnapshot().binaryCommand, '/usr/local/bin/ce');

  assert.equal(fsm.onServerReady(52145), true);
  assert.equal(fsm.getState(), 'Ready');
  assert.equal(fsm.getSnapshot().port, 52145);
  assert.equal(fsm.getSnapshot().retryCount, 0);

  assert.equal(fsm.beginStop(), true);
  assert.equal(fsm.getState(), 'Stopping');
  assert.equal(fsm.onStopped(), true);
  assert.equal(fsm.getState(), 'Idle');

  assert.deepEqual(
    transitions.map((t) => `${t.from}->${t.to}`),
    [
      'Idle->Discovering',
      'Discovering->Starting',
      'Starting->Ready',
      'Ready->Stopping',
      'Stopping->Idle',
    ]
  );
});

test('EngineLifecycleFsm: binary not found in Discovering transitions directly to Failed with 0 retries', () => {
  const fsm = new EngineLifecycleFsm();
  fsm.requestStart();
  assert.equal(fsm.getState(), 'Discovering');

  assert.equal(fsm.onBinaryNotFound('ce binary missing'), true);
  const snap = fsm.getSnapshot();
  assert.equal(snap.state, 'Failed');
  assert.equal(snap.retryCount, 0);
  assert.equal(snap.failure?.kind, 'binary-not-found');
  assert.equal(snap.failure?.reason, 'ce binary missing');
});

test('EngineLifecycleFsm: fatal exit code (missing .NET runtime / invalid flag) transitions directly to Failed with 0 retries', () => {
  const fsm = new EngineLifecycleFsm();
  fsm.requestStart();
  fsm.onBinaryDiscovered('ce.exe');
  assert.equal(fsm.getState(), 'Starting');

  const nextState = fsm.onProcessFailure({
    reason: 'Missing .NET 11 runtime',
    exitCode: 2147516566,
    stderr: 'FrameworkMissingFailure: Microsoft.NETCore.App 11.0 not found (0x80008096)',
  });

  assert.equal(nextState, 'Failed');
  assert.equal(fsm.getSnapshot().retryCount, 0);
  assert.equal(fsm.getSnapshot().failure?.kind, 'fatal-exit');

  // Verify invalid CLI flag is also classified as fatal
  assert.equal(
    isFatalEngineExit(1, 'Unrecognized command or argument --bad-flag'),
    true
  );
});

test('EngineLifecycleFsm: transient startup failure retries up to maxRetries before entering recoverable Failed', () => {
  const fsm = new EngineLifecycleFsm(2);
  fsm.requestStart();
  fsm.onBinaryDiscovered('ce');
  assert.equal(fsm.getState(), 'Starting');

  // Transient Windows binary-replace / port-busy errors must NOT be treated as fatal
  assert.equal(isFatalEngineExit(1, 'Access is denied (os error 5)'), false);
  assert.equal(isFatalEngineExit(1, 'EBUSY: resource busy or locked'), false);

  // 1st transient error -> RetryingOnce (1/2)
  const afterFirst = fsm.onProcessFailure({
    reason: 'Port 52100 already in use (EADDRINUSE)',
    exitCode: 1,
    stderr: 'Failed to bind to address http://127.0.0.1:52100: address already in use.',
  });
  assert.equal(afterFirst, 'RetryingOnce');
  assert.equal(fsm.getSnapshot().retryCount, 1);
  assert.equal(fsm.getSnapshot().maxRetries, 2);

  // 2nd transient error -> RetryingOnce (2/2)
  const afterSecond = fsm.onProcessFailure({
    reason: 'Binary temporarily locked during update',
    exitCode: 1,
    stderr: 'EBUSY: resource busy',
  });
  assert.equal(afterSecond, 'RetryingOnce');
  assert.equal(fsm.getSnapshot().retryCount, 2);

  // 3rd transient error after budget exhausted -> recoverable Failed
  const afterThird = fsm.onProcessFailure({
    reason: 'Port still occupied on retry',
    exitCode: 1,
    stderr: 'EADDRINUSE',
  });
  assert.equal(afterThird, 'Failed');
  assert.equal(fsm.getSnapshot().failure?.kind, 'transient-exhausted');
  assert.equal(fsm.isRecoverableFailure(), true);

  // Background auto-recovery transitions transient Failed -> Discovering
  assert.equal(fsm.beginAutoRecovery(), true);
  assert.equal(fsm.getState(), 'Discovering');
  assert.equal(fsm.getSnapshot().retryCount, 0);
});

test('EngineLifecycleFsm: Starting -> RetryingOnce -> Ready succeeds and resets retryCount', () => {
  const fsm = new EngineLifecycleFsm();
  fsm.requestStart();
  fsm.onBinaryDiscovered('ce');

  fsm.onProcessFailure({
    reason: 'Transient startup timeout',
    isTimeout: true,
  });
  assert.equal(fsm.getState(), 'RetryingOnce');
  assert.equal(fsm.getSnapshot().retryCount, 1);

  assert.equal(fsm.onServerReady(53000), true);
  assert.equal(fsm.getState(), 'Ready');
  assert.equal(fsm.getSnapshot().port, 53000);
  assert.equal(fsm.getSnapshot().retryCount, 0);
  assert.equal(fsm.getSnapshot().failure, null);
});

test('EngineLifecycleFsm: Ready -> RetryingOnce -> Ready recovers cleanly across repeated kills/restarts', () => {
  const fsm = new EngineLifecycleFsm();
  fsm.requestStart();
  fsm.onBinaryDiscovered('ce');
  fsm.onServerReady(54000);
  assert.equal(fsm.getState(), 'Ready');

  // 1st unexpected kill while Ready -> RetryingOnce -> Ready
  const stateAfterFirstKill = fsm.onProcessFailure({
    reason: 'Process exited unexpectedly with code 1',
    exitCode: 1,
  });
  assert.equal(stateAfterFirstKill, 'RetryingOnce');
  assert.equal(fsm.getSnapshot().retryCount, 1);

  assert.equal(fsm.onServerReady(54000), true);
  assert.equal(fsm.getState(), 'Ready');
  assert.equal(fsm.getSnapshot().retryCount, 0);

  // 2nd unexpected kill later -> recovers cleanly again instead of locking in Failed
  const stateAfterSecondKill = fsm.onProcessFailure({
    reason: 'Process killed again during rebuild',
    exitCode: 1,
  });
  assert.equal(stateAfterSecondKill, 'RetryingOnce');
  assert.equal(fsm.getSnapshot().retryCount, 1);

  assert.equal(fsm.onServerReady(54000), true);
  assert.equal(fsm.getState(), 'Ready');
});

test('EngineLifecycleFsm: fatal Failed state blocks beginAutoRecovery() and ONLY leaves via explicit retry() or setting change', () => {
  const fsm = new EngineLifecycleFsm();
  fsm.requestStart();
  fsm.onBinaryNotFound('ce not found');
  assert.equal(fsm.getState(), 'Failed');
  assert.equal(fsm.isRecoverableFailure(), false);

  // Automatic calls and background auto-recovery must NOT leave fatal Failed
  assert.equal(fsm.requestStart(), false);
  assert.equal(fsm.beginAutoRecovery(), false);
  assert.equal(fsm.onBinaryDiscovered('ce'), false);
  assert.equal(fsm.onServerReady(52100), false);
  assert.equal(fsm.getState(), 'Failed');

  // Explicit user retry() transitions Failed -> Discovering and resets retryCount
  assert.equal(fsm.retry(), true);
  assert.equal(fsm.getState(), 'Discovering');
  assert.equal(fsm.getSnapshot().retryCount, 0);
  assert.equal(fsm.getSnapshot().failure, null);

  // Fail again and recover via settings change
  fsm.onBinaryNotFound('still missing');
  assert.equal(fsm.getState(), 'Failed');
  assert.equal(fsm.onExecutableSettingChanged(), true);
  assert.equal(fsm.getState(), 'Discovering');
});
