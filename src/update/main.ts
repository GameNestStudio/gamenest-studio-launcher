// The small window "GameNest wird aktualisiert …" (src-tauri/src/self_update). It starts hidden
// and appears once the first frame is painted, like the main window.
import { mount, tick } from "svelte";
import "../app.css";
import UpdateWindow from "./UpdateWindow.svelte";
import { showWindow } from "../lib/window";

const target = document.getElementById("app");
if (!target) throw new Error("#app fehlt in update.html");

mount(UpdateWindow, { target });

tick()
  .then(() => document.fonts.ready)
  .finally(() => requestAnimationFrame(() => void showWindow()));
