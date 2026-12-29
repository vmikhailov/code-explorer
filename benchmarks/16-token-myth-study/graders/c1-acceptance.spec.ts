import * as lruMod from 'src/utils/lru-map.util';
import * as truncMod from 'src/utils/truncate-string-to-utf8-byte-budget.util';
import * as deadlineMod from 'src/utils/with-deadline';
import * as versionMod from 'src/utils/version/compare-version-minor-and-major';

describe('C1-T01: LRU map peekLruEntry & negative maxEntries', () => {
  it('peekLruEntry returns value without altering insertion recency', () => {
    const map = new Map<string, number>([
      ['a', 1],
      ['b', 2],
      ['c', 3],
    ]);
    const peekLruEntry = (lruMod as any).peekLruEntry;
    expect(typeof peekLruEntry).toBe('function');
    expect(peekLruEntry({ map, key: 'a' })).toBe(1);
    expect(peekLruEntry({ map, key: 'missing' })).toBeUndefined();
    expect([...map.keys()]).toEqual(['a', 'b', 'c']);
    lruMod.evictLeastRecentlyUsed({ map, maxEntries: 2 });
    expect([...map.keys()]).toEqual(['b', 'c']);
  });

  it('evictLeastRecentlyUsed treats maxEntries <= 0 as cap 0', () => {
    const map = new Map<string, number>([
      ['a', 1],
      ['b', 2],
    ]);
    const evicted = lruMod.evictLeastRecentlyUsed({ map, maxEntries: -5 });
    expect(evicted).toBe(2);
    expect(map.size).toBe(0);
  });
});

describe('C1-T02: UTF-8 byte-budget boundary safety', () => {
  it('never emits U+FFFD when splitting 2-byte, 3-byte, or 4-byte UTF-8 chars', () => {
    // 4-byte emoji: '🚀' = 4 bytes; 'a🚀b' = 1 + 4 + 1 = 6 bytes
    const r1 = truncMod.truncateStringToUtf8ByteBudget('a🚀b', 3);
    expect(r1.truncated).toBe(true);
    expect(r1.value).toBe(`a${truncMod.TRUNCATION_SENTINEL}`);
    expect(r1.value.includes('\uFFFD')).toBe(false);

    // 2-byte Cyrillic: 'Привет' = 12 bytes
    const r2 = truncMod.truncateStringToUtf8ByteBudget('Привет', 5);
    expect(r2.truncated).toBe(true);
    expect(r2.value).toBe(`Пр${truncMod.TRUNCATION_SENTINEL}`);
    expect(r2.value.includes('\uFFFD')).toBe(false);

    // 3-byte CJK: '日本語' = 9 bytes
    const r3 = truncMod.truncateStringToUtf8ByteBudget('日本語', 5);
    expect(r3.truncated).toBe(true);
    expect(r3.value).toBe(`日${truncMod.TRUNCATION_SENTINEL}`);
    expect(r3.value.includes('\uFFFD')).toBe(false);
  });

  it('handles maxBytes <= 0 cleanly for empty and non-empty strings', () => {
    const rNonEmpty = truncMod.truncateStringToUtf8ByteBudget('hello', 0);
    expect(rNonEmpty).toEqual({
      value: truncMod.TRUNCATION_SENTINEL,
      originalBytes: 5,
      truncated: true,
    });
    const rNeg = truncMod.truncateStringToUtf8ByteBudget('hello', -10);
    expect(rNeg).toEqual({
      value: truncMod.TRUNCATION_SENTINEL,
      originalBytes: 5,
      truncated: true,
    });
    const rEmpty = truncMod.truncateStringToUtf8ByteBudget('', 0);
    expect(rEmpty).toEqual({
      value: '',
      originalBytes: 0,
      truncated: false,
    });
  });
});

describe('C1-T03: withDeadline AbortSignal support', () => {
  it('rejects immediately on pre-aborted signal without calling onSettleAfterDeadline', async () => {
    const controller = new AbortController();
    const customErr = new Error('pre-aborted');
    controller.abort(customErr);
    const onLate = jest.fn();

    await expect(
      (deadlineMod.withDeadline as any)({
        promise: Promise.resolve('ok'),
        timeoutMs: 5000,
        createTimeoutError: () => new Error('timeout'),
        onSettleAfterDeadline: onLate,
        signal: controller.signal,
      }),
    ).rejects.toBe(customErr);

    await Promise.resolve();
    await Promise.resolve();
    expect(onLate).not.toHaveBeenCalled();
  });

  it('rejects on mid-flight abort and does not call onSettleAfterDeadline', async () => {
    const controller = new AbortController();
    const abortErr = new Error('cancelled');
    const onLate = jest.fn();
    let resolvePromise!: (v: string) => void;
    const pending = new Promise<string>((r) => {
      resolvePromise = r;
    });

    const p = (deadlineMod.withDeadline as any)({
      promise: pending,
      timeoutMs: 5000,
      createTimeoutError: () => new Error('timeout'),
      onSettleAfterDeadline: onLate,
      signal: controller.signal,
    });

    controller.abort(abortErr);
    await expect(p).rejects.toBe(abortErr);
    resolvePromise('late');
    await Promise.resolve();
    await Promise.resolve();
    expect(onLate).not.toHaveBeenCalled();
  });
});

describe('C1-T04: isVersionWithinMinorRange', () => {
  it('checks inclusive major.minor bounds ignoring patch', () => {
    const fn = (versionMod as any).isVersionWithinMinorRange;
    expect(typeof fn).toBe('function');
    expect(fn('1.2.99', '1.2.0', '1.5.0')).toBe(true);
    expect(fn('1.5.0', '1.2.3', '1.5.9')).toBe(true);
    expect(fn('1.3.4', '1.2.0', '1.5.0')).toBe(true);
    expect(fn('1.1.9', '1.2.0', '1.5.0')).toBe(false);
    expect(fn('1.6.0', '1.2.0', '1.5.0')).toBe(false);
    expect(fn('1.3.0', '1.5.0', '1.2.0')).toBe(false);
  });

  it('throws on invalid semver inputs', () => {
    const fn = (versionMod as any).isVersionWithinMinorRange;
    expect(() => fn('not-a-version', '1.0.0', '2.0.0')).toThrow();
    expect(() => fn('1.0.0', 'bad', '2.0.0')).toThrow();
    expect(() => fn('1.0.0', '1.0.0', 'bad')).toThrow();
  });
});
