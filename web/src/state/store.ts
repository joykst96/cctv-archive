import { useSyncExternalStore } from "react";

export class Store<T extends object> {
  private listeners = new Set<() => void>();
  constructor(private value: T) {}

  get = () => this.value;

  set(patch: Partial<T>) {
    if ((Object.keys(patch) as (keyof T)[]).every((k) => Object.is(this.value[k], patch[k]))) return;
    this.value = { ...this.value, ...patch };
    this.listeners.forEach((f) => f());
  }

  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  };
}

/** `pick`은 이미 상태에 있는 값을 돌려줘야 한다. 새 객체를 만들면 끝없이 다시 그린다. */
export const useStore = <T extends object, U>(store: Store<T>, pick: (s: T) => U): U =>
  useSyncExternalStore(store.subscribe, () => pick(store.get()));
