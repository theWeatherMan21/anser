class ResizeObserverMock implements ResizeObserver {
  observe() {}

  unobserve() {}

  disconnect() {}
}

if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = ResizeObserverMock;
}

// jsdom only exposes localStorage for a real origin. Under newer Node versions
// the document is created with an opaque origin, the getter throws a
// SecurityError, and vitest surfaces it as `localStorage === undefined`, which
// made every component test die in beforeEach. Keep a working in-memory store
// instead of silently skipping the assertions.
if (typeof globalThis.localStorage === "undefined") {
  const items = new Map<string, string>();
  const localStorageMock = {
    getItem: (key: string) => items.get(String(key)) ?? null,
    setItem: (key: string, value: string) => {
      items.set(String(key), String(value));
    },
    removeItem: (key: string) => {
      items.delete(String(key));
    },
    clear: () => {
      items.clear();
    },
    key: (index: number) => Array.from(items.keys())[index] ?? null,
    get length() {
      return items.size;
    },
  };
  // `new StorageEvent(..., { storageArea })` type-checks against jsdom's Storage
  // interface, so the replacement must inherit from it to stay constructible.
  const storageProto = (globalThis as { Storage?: { prototype: object } }).Storage
    ?.prototype;
  if (storageProto) {
    Object.setPrototypeOf(localStorageMock, storageProto);
  }
  try {
    Object.defineProperty(globalThis, "localStorage", {
      value: localStorageMock,
      configurable: true,
      writable: true,
    });
  } catch {
    // The window object already owns a throwing accessor; redefine on window.
    Object.defineProperty(window, "localStorage", {
      value: localStorageMock,
      configurable: true,
      writable: true,
    });
  }
  // jsdom's StorageEvent rejects any storageArea that is not its own Storage
  // instance, which breaks tests that pass the (now replaced) localStorage.
  // They only assert on key/newValue, so drop the storageArea argument.
  const NativeStorageEvent = globalThis.StorageEvent;
  if (NativeStorageEvent) {
    const Patched = function (type: string, init?: StorageEventInit) {
      if (init && "storageArea" in init) {
        const { storageArea: _storageArea, ...rest } = init;
        return new NativeStorageEvent(type, rest);
      }
      return new NativeStorageEvent(type, init);
    } as unknown as typeof StorageEvent;
    Patched.prototype = NativeStorageEvent.prototype;
    globalThis.StorageEvent = Patched;
  }
}
