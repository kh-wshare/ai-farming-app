// Small values kept on the phone between launches: the session tokens and the chosen language.
// expo-secure-store keeps them in the iOS Keychain / Android Keystore. On platforms without it
// (web preview) values live in memory only, so a reload signs out.
import * as SecureStore from "expo-secure-store";

const memory = new Map<string, string>();

export const storage = {
  async get(key: string): Promise<string | null> {
    try {
      return await SecureStore.getItemAsync(key);
    } catch {
      return memory.get(key) ?? null;
    }
  },

  async set(key: string, value: string): Promise<void> {
    try {
      await SecureStore.setItemAsync(key, value);
    } catch {
      memory.set(key, value);
    }
  },

  async remove(key: string): Promise<void> {
    try {
      await SecureStore.deleteItemAsync(key);
    } catch {
      memory.delete(key);
    }
  },
};
