// Push notifications (FR-12). After sign-in the app sends farm-api this phone's FCM token, at
// every start too (farm-api forgets tokens unused for 60 days), and removes it on sign-out.
//
// Android only for now: getDevicePushTokenAsync gives an FCM token there, but an APNs token on
// iOS, which FCM's API does not take without the Firebase SDK. Push needs a development or store
// build with android.googleServicesFile set in app.json (Expo Go has no remote push on Android).
// Without one, registering fails quietly and the farmer gets SMS instead.
import * as Notifications from "expo-notifications";
import { Platform } from "react-native";

import { api } from "./api";
import { storage } from "./storage";

const TOKEN_KEY = "push.token";

export const push = {
  /** Asks for permission and registers the token; false when push is not available. */
  async register(): Promise<boolean> {
    if (Platform.OS !== "android") return false;
    try {
      const { status } = await Notifications.requestPermissionsAsync();
      if (status !== "granted") return false;
      const { data } = await Notifications.getDevicePushTokenAsync();
      if (typeof data !== "string") return false;
      await api.registerPushToken(data, "android");
      await storage.set(TOKEN_KEY, data);
      return true;
    } catch {
      return false;
    }
  },

  /** Stops this phone getting the signed-in user's notifications. Best effort: sign-out goes on. */
  async unregister(): Promise<void> {
    try {
      const token = await storage.get(TOKEN_KEY);
      if (token) await api.removePushToken(token);
    } catch {
      // Offline: the token expires on the server after 60 days unused.
    }
    await storage.remove(TOKEN_KEY).catch(() => undefined);
  },
};
