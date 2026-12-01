/** Props for `mount` that a test can change afterwards: assign to the returned object, then flushSync(). */
export function reactiveProps<T extends object>(init: T): T {
  const p = $state(init);
  return p;
}
