// Pack downloads as one queue for the whole app (3.0.9, author: "a person
// should just open Settings and click to download everything easily").
// Cards anywhere (Settings, a tool asking for its pack) read the same state,
// so a download keeps going when you leave the page, and "Download all"
// fetches the missing packs one after another.

import { errorText, t } from "../i18n/index.svelte";
import * as ipc from "../ipc";
import type { PackInfo, Settings } from "../types";
import { app, toast } from "./app.svelte";
import { confirm } from "./confirm.svelte";

interface Active {
  id: string;
  jobId: string;
  progress: number;
  cancelling: boolean;
}

export const packs = $state<{
  infos: PackInfo[];
  queue: string[];
  active: Active | null;
  /** Bumped after every install or removal, for cards to tell their tool. */
  changed: number;
}>({ infos: [], queue: [], active: null, changed: 0 });

let listening = false;

export async function refreshPacks(): Promise<void> {
  if (!listening) {
    listening = true;
    void ipc.onJobProgress((p) => {
      if (packs.active && p.jobId === packs.active.jobId)
        packs.active.progress = p.fraction;
    });
  }
  try {
    packs.infos = await ipc.listPacks();
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)));
  }
}

export function packInfo(id: string): PackInfo | undefined {
  return packs.infos.find((p) => p.id === id);
}

/** Downloads are off until the user allows the network; ask once, here. */
async function networkAllowed(): Promise<boolean> {
  const s = app.settings;
  if (!s) return false;
  if (s.privacy.allowNetwork) return true;
  const yes = await confirm(t("pack.askNetwork"), {
    okLabel: t("pack.allowNetwork"),
  });
  if (!yes) return false;
  s.privacy.allowNetwork = true;
  // The backend checks the saved settings: save before the first download.
  try {
    await ipc.setSettings($state.snapshot(s) as Settings);
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)));
    return false;
  }
  return true;
}

/** Puts packs in the download queue (skipping installed and queued ones). */
export async function downloadPacks(ids: string[]): Promise<void> {
  const wanted = ids.filter(
    (id) =>
      !packInfo(id)?.installed &&
      !packs.queue.includes(id) &&
      packs.active?.id !== id,
  );
  if (wanted.length === 0 || !(await networkAllowed())) return;
  packs.queue.push(...wanted);
  if (!packs.active) void pump();
}

async function pump(): Promise<void> {
  while (packs.queue.length > 0) {
    const id = packs.queue.shift()!;
    const name = t(`pack.${id}.name`);
    packs.active = {
      id,
      jobId: ipc.newJobId(`pack-${id}`),
      progress: 0,
      cancelling: false,
    };
    try {
      await ipc.installPack(packs.active.jobId, id);
      toast(t("pack.done", { name }));
    } catch (e) {
      const err = ipc.asMoryError(e);
      if (err.code === "cancelled") packs.queue = [];
      else toast(`${name}: ${errorText(err)}`);
    }
    packs.active = null;
    await refreshPacks();
    packs.changed++;
  }
}

/** Takes a pack out of the queue, or stops its download (and the rest). */
export function cancelPack(id: string): void {
  if (packs.active?.id === id) {
    packs.active.cancelling = true;
    void ipc.cancelJob(packs.active.jobId);
  } else {
    packs.queue = packs.queue.filter((q) => q !== id);
  }
}

export function cancelAllPacks(): void {
  packs.queue = [];
  if (packs.active) cancelPack(packs.active.id);
}

/** "Install from file…" and Remove run outside the queue. */
export async function installPackFromFile(
  id: string,
  path: string,
): Promise<void> {
  const jobId = ipc.newJobId(`pack-${id}`);
  packs.active = { id, jobId, progress: 0, cancelling: false };
  try {
    await ipc.installPackFile(jobId, path);
    toast(t("pack.done", { name: t(`pack.${id}.name`) }));
  } catch (e) {
    const err = ipc.asMoryError(e);
    if (err.code !== "cancelled") toast(errorText(err));
  } finally {
    packs.active = null;
    await refreshPacks();
    packs.changed++;
    if (packs.queue.length > 0) void pump();
  }
}

export async function removePack(id: string): Promise<void> {
  try {
    await ipc.removePack(id);
    toast(t("pack.removed", { name: t(`pack.${id}.name`) }));
  } catch (e) {
    toast(errorText(ipc.asMoryError(e)));
  }
  await refreshPacks();
  packs.changed++;
}
