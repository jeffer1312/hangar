// Leitura tolerante das respostas da bancada, dividida entre as comparações (`bench.ts`) e o duelo (`benchDuel.ts`).
export type Obj = Record<string, unknown>;
export const isObj = (v: unknown): v is Obj => !!v && typeof v === 'object' && !Array.isArray(v);
export const obj = (v: unknown): Obj => (isObj(v) ? v : {});
export const str = (v: unknown) => (typeof v === 'string' ? v : '');
export const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
/** Número ou lista: a lista conta pelo tamanho. */
export const count = (v: unknown) => (Array.isArray(v) ? v.length : Math.max(0, Math.round(num(v) ?? 0)));
export const strs = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []);
/** Item que não é objeto fica de fora; campo ausente ou de outro tipo vira o padrão. */
export const list = <T>(v: unknown, read: (o: Obj) => T): T[] => (Array.isArray(v) ? v.filter(isObj).map(read) : []);
/** Texto, ou o objeto em JSON: o motivo de uma falha não some por vir num formato inesperado. */
export const textOrJson = (v: unknown) => (v == null ? null : typeof v === 'string' ? v || null : JSON.stringify(v));
export const oneOf = <T extends string>(v: unknown, options: readonly T[], fallback: T): T => (options.includes(v as T) ? (v as T) : fallback);
