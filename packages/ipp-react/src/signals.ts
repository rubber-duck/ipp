import { useState, useSyncExternalStore } from "react";

type Scalar = string | number | boolean;

/** A writable application value. Passing the signal itself binds a field.
 * Reading .value returns a snapshot. Use useSignalValue to subscribe React. */
export class Signal<T extends Scalar> {
  #value: T;
  #listeners: readonly ((value: T) => void)[] = [];

  constructor(initial: T) {
    if (!["string", "number", "boolean"].includes(typeof initial))
      throw new TypeError("Signals require a string, number or boolean");
    this.#value = initial;
  }

  get value(): T {
    return this.#value;
  }

  set value(value: T) {
    if (typeof value !== typeof this.#value)
      throw new TypeError("A signal cannot change scalar type");
    if (Object.is(value, this.#value)) return;
    this.#value = value;
    // Snapshot membership on subscribe/unsubscribe, outside the hot path.
    // A failing consumer must not prevent other roots from seeing the change.
    let errors: unknown[] | undefined;
    for (const listener of this.#listeners) {
      try {
        listener(value);
      } catch (error) {
        (errors ??= []).push(error);
      }
    }
    if (errors) throw new AggregateError(errors, "Signal listener failed");
  }

  /** Synchronous change notifications. Returns an idempotent unsubscribe. */
  readonly subscribe = (listener: (value: T) => void): (() => void) => {
    const notify = (value: T) => listener(value);
    this.#listeners = [...this.#listeners, notify];
    return () => {
      this.#listeners = this.#listeners.filter((entry) => entry !== notify);
    };
  };
}

// Widen literals so a signal initialized with e.g. 0 can accept any number.
export function signal(initial: number): Signal<number>;
export function signal(initial: string): Signal<string>;
export function signal(initial: boolean): Signal<boolean>;
export function signal<T extends Scalar>(initial: T) {
  return new Signal(initial);
}

/** One signal for the component lifetime. The initial value is read on mount. */
export function useSignal(initial: number): Signal<number>;
export function useSignal(initial: string): Signal<string>;
export function useSignal(initial: boolean): Signal<boolean>;
export function useSignal<T extends Scalar>(initial: T) {
  return useState(() => new Signal(initial))[0];
}

/** Subscribe this React component when the value affects derived JSX. */
export function useSignalValue<T extends Scalar>(source: Signal<T>): T {
  const snapshot = () => source.value;
  return useSyncExternalStore(source.subscribe, snapshot, snapshot);
}
