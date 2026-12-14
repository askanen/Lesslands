export const LEGACY_PACKAGE = 'deepslate-0.24';
export const CURRENT_PACKAGE = 'deepslate';

const requested = process.env.DEEPSLATE ?? '0.24';
if (!['0.27', '0.24'].includes(requested)) {
  throw new Error(`DEEPSLATE must be 0.24 or 0.27, not ${requested}`);
}

export const PACKAGE = requested === '0.24' ? LEGACY_PACKAGE : CURRENT_PACKAGE;
export const ds = await import(PACKAGE);
export const legacy = await import(LEGACY_PACKAGE);
export const isLegacy = PACKAGE === LEGACY_PACKAGE;
