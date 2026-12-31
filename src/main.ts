import { mount, tick } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { launcher } from "./lib/launcher.svelte";
import { showWindow } from "./lib/window";
import { waitForStartup } from "./lib/startup";

const target = document.getElementById("app");
if (!target) throw new Error("#app fehlt in index.html");

// Nothing starts before the update check has decided: no account call before the account sync
// runs, and no main window while a new launcher installs.
await waitForStartup();

mount(App, { target });

// Leftover from the first build, which kept sample data in the browser storage.
localStorage.removeItem("gamenest.launcher.v1");

// The window starts hidden and appears only once the first real frame is painted,
// so the player never sees a white or half-built window.
launcher
  .init()
  .then(() => tick())
  .then(() => document.fonts.ready)
  .finally(() => requestAnimationFrame(() => void showWindow()));
