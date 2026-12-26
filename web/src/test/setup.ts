// Vitest セットアップファイル
import "@testing-library/jest-dom";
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

// React/PixiJS の警告を抑えるためのモック定義など
