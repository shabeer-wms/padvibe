import { pushNotice } from './stores';

/** Fire-and-forget a backend call; a rejection becomes a toast instead of an unhandled error. */
export const act = (p: Promise<unknown>): void => {
  p.catch((e) => pushNotice(String(e?.message ?? e)));
};
