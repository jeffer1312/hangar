// Armazenamento em memória, um por instância: quem confere o que foi gravado traz o próprio dublê.
export const createMMKV = (_options?: { id: string }) => {
  const data = new Map<string, unknown>();
  const read = (key: string) => data.get(key);
  return { getString: read, getBoolean: read, getNumber: read, set: (key: string, value: unknown) => { data.set(key, value); },
    remove: (key: string) => data.delete(key), contains: (key: string) => data.has(key), getAllKeys: () => [...data.keys()], clearAll: () => data.clear() };
};
