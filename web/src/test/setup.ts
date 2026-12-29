// Vitest セットアップファイル
import "@testing-library/jest-dom/vitest";
import { vi } from "vitest";

// Node 25 以降は localStorage を組み込みで持つが、起動時にファイルを渡さないと undefined になり、
// jsdom の localStorage を隠してしまう。使えないときだけ jsdom のものへ戻す。
if (!globalThis.localStorage) {
  const { jsdom } = globalThis as unknown as { jsdom: { window: Window } };
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: jsdom.window.localStorage,
  });
}

// Web Worker の最小限のモック
class WorkerMock {
  url: string;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  constructor(stringUrl: string) {
    this.url = stringUrl;
  }
  postMessage() {}
  terminate() {}
}

globalThis.Worker = WorkerMock as unknown as typeof Worker;

// PixiJSやその他のライブラリで使われるURLオブジェクトなどのモック
globalThis.URL.createObjectURL = vi.fn(() => "mock-url");

// jsdom にない、Mantine が使うブラウザの機能
window.matchMedia = (query: string) =>
  ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }) as MediaQueryList;

globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
