import {
  DUALSENSE_EDGE_PRODUCT_ID,
  DUALSENSE_PRODUCT_ID,
  DUALSENSE_VENDOR_ID,
  USB_INPUT_REPORT_ID,
  USB_OUTPUT_REPORT_ID,
  buildUsbOutputReport,
  isDualSenseEdge,
  parseUsbInputReport,
  type DualSenseOutputState,
  type DualSenseState,
  type DualSenseTriggerMode,
} from "@openmouse/controller-protocol/sony";
import { invoke } from "@tauri-apps/api/core";
import { describeKeyboard } from "./keyboards";
import { listHidInterfaces, TauriHidDevice, type HidInterfaceInfo } from "./native-hid/tauri-hid-device";

const PRODUCTS = new Set([DUALSENSE_PRODUCT_ID, DUALSENSE_EDGE_PRODUCT_ID]);
const FIRST_REPORT_MS = 1500;
const STALE_MS = 1500;
const RECHECK_MS = 2000;
const TRIGGER_MODES: DualSenseTriggerMode[] = ["off", "rigid", "pulse", "rigidA", "rigidB", "rigidAB", "pulseA", "pulseB", "pulseAB"];

export interface ControllerCandidate {
  info: HidInterfaceInfo;
  brands: string[];
  kind: "keyboard";
  controller: true;
}

type Session = {
  device: TauriHidDevice;
  layout: string;
  heard: number;
  latest: DualSenseState | null;
  bluetooth: boolean;
  sequence: number;
  ready: Promise<void>;
};

const BT_INPUT_REPORT_ID = 0x31;
const BT_OUTPUT_REPORT_ID = 0x31;
const BT_OUTPUT_LENGTH = 78;
const CALIBRATION_FEATURE_ID = 0x05;

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (const b of bytes) crc = CRC_TABLE[(crc ^ b) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function bluetoothOutput(usb: Uint8Array, sequence: number): Uint8Array {
  const bt = new Uint8Array(BT_OUTPUT_LENGTH);
  bt[0] = BT_OUTPUT_REPORT_ID;
  bt[1] = (sequence & 0x0f) << 4;
  bt[2] = 0x10;
  bt.set(usb.subarray(1, 48), 3);
  const signed = new Uint8Array(BT_OUTPUT_LENGTH - 4 + 1);
  signed[0] = 0xa2;
  signed.set(bt.subarray(0, BT_OUTPUT_LENGTH - 4), 1);
  new DataView(bt.buffer).setUint32(BT_OUTPUT_LENGTH - 4, crc32(signed), true);
  return bt;
}

type Output = DualSenseOutputState & { leftMotor: number; rightMotor: number; micLed: boolean };

const sessions = new Map<string, Session>();
const outputs = new Map<string, Output>();
const infoSections = new Map<string, unknown[]>();

export const isController = (candidate: unknown): boolean => (candidate as { controller?: boolean })?.controller === true;

export async function listControllers(): Promise<ControllerCandidate[]> {
  const found = await listHidInterfaces([DUALSENSE_VENDOR_ID]);
  return found
    .filter((info) => PRODUCTS.has(info.productId))
    .map((info) => ({ info, brands: ["Sony"], kind: "keyboard", controller: true }));
}

function outputFor(key: string): Output {
  let state = outputs.get(key);
  if (!state) {
    state = {
      leftMotor: 0,
      rightMotor: 0,
      micLed: false,
      leftTrigger: { mode: "off", forces: [0, 0, 0] },
      rightTrigger: { mode: "off", forces: [0, 0, 0] },
      lightbar: { playerLeds: 1, brightness: "high", color: { r: 0, g: 0, b: 255 } },
    };
    outputs.set(key, state);
  }
  return state;
}

async function open(info: HidInterfaceInfo): Promise<Session> {
  info = known.get(info.key) ?? info;
  const layout = JSON.stringify(info.collections ?? []);
  const existing = sessions.get(info.key);
  if (existing && existing.layout === layout && (existing.latest === null || Date.now() - existing.heard < STALE_MS)) {
    await existing.ready;
    return existing;
  }
  if (existing) {
    console.warn(`[controller] reopen ${info.key}: layoutChanged=${existing.layout !== layout} silentMs=${Date.now() - existing.heard}`);
    sessions.delete(info.key);
    await existing.device.close().catch(() => undefined);
    await invoke("hid_forget", { vendorId: info.vendorId, productId: info.productId }).catch(() => undefined);
  }
  known.set(info.key, info);
  const bluetooth = !idsOf(info, "outputReports").includes(USB_OUTPUT_REPORT_ID);
  console.warn(`[controller] ${info.key} opened over ${bluetooth ? "Bluetooth" : "USB"}`);
  const device = new TauriHidDevice(info);
  const edge = isDualSenseEdge(info.productId);
  const session: Session = { device, layout, heard: Date.now(), latest: null, bluetooth, sequence: 0, ready: Promise.resolve() };
  sessions.set(info.key, session);
  session.ready = (async () => {
    let first!: () => void;
    const arrived = new Promise<void>((resolve) => { first = resolve; });
    device.addEventListener("inputreport", (event) => {
      if (event.reportId !== (bluetooth ? BT_INPUT_REPORT_ID : USB_INPUT_REPORT_ID)) return;
      const body = new Uint8Array(event.data.buffer, event.data.byteOffset, event.data.byteLength);
      const report = new Uint8Array(64);
      report[0] = USB_INPUT_REPORT_ID;
      report.set(bluetooth ? body.subarray(1, 64) : body.subarray(0, 63), 1);
      try {
        session.latest = parseUsbInputReport(report, { isEdge: edge });
        session.heard = Date.now();
        first();
      } catch {
        return;
      }
    });
    try {
      await device.open();
    } catch (error) {
      sessions.delete(info.key);
      throw error;
    }
    const waitFirst = () => Promise.race([arrived, new Promise((resolve) => setTimeout(resolve, FIRST_REPORT_MS))]);
    await waitFirst();
    if (session.latest) return;
    void device.receiveFeatureReport(CALIBRATION_FEATURE_ID).catch(() => undefined);
    await waitFirst();
  })();
  await session.ready;
  if (outputs.has(info.key) && session.latest) void send(info).catch(() => undefined);
  return session;
}

const known = new Map<string, HidInterfaceInfo>();

let rechecking = false;

setInterval(async () => {
  if (rechecking || known.size === 0) return;
  rechecking = true;
  try {
    const present = await listHidInterfaces([DUALSENSE_VENDOR_ID]).catch(() => []);
    for (const [key, old] of known) {
      const info = present.find((i) => i.key === key) ?? old;
      const session = sessions.get(key);
      const fresh = session && (session.latest === null || Date.now() - session.heard < STALE_MS);
      if (fresh && session.layout === JSON.stringify(info.collections ?? [])) continue;
      known.set(key, info);
      await open(info).catch(() => undefined);
    }
  } finally {
    rechecking = false;
  }
}, RECHECK_MS);

export async function controllerInput(info: HidInterfaceInfo): Promise<(DualSenseState & { transport: string }) | null> {
  const session = await open(known.get(info.key) ?? info);
  return session.latest && { ...session.latest, transport: session.bluetooth ? "Bluetooth" : "USB" };
}

async function send(info: HidInterfaceInfo): Promise<void> {
  info = known.get(info.key) ?? info;
  const session = await open(info);
  const report = buildUsbOutputReport(outputFor(info.key));
  try {
    if (session.bluetooth) {
      await session.device.sendReport(BT_OUTPUT_REPORT_ID, bluetoothOutput(report, session.sequence++).subarray(1));
    } else {
      await session.device.sendReport(USB_OUTPUT_REPORT_ID, report.subarray(1));
    }
  } catch (error) {
    if (sessions.get(info.key) === session) sessions.delete(info.key);
    throw error;
  }
}

export async function controllerBluetooth(info: HidInterfaceInfo): Promise<boolean> {
  return (await open(info)).bluetooth === true;
}

function hexColor(value: unknown): { r: number; g: number; b: number } {
  const hex = String(value).replace(/^#/, "").slice(0, 6);
  if (!/^[0-9a-f]{6}$/i.test(hex)) throw new Error(`Not a colour: ${value}`);
  const n = parseInt(hex, 16);
  return { r: n >> 16, g: (n >> 8) & 0xff, b: n & 0xff };
}

const toHex = ({ r, g, b }: { r: number; g: number; b: number }) =>
  `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;

const byte = (value: unknown) => Math.max(0, Math.min(255, Math.round(Number(value) || 0)));

function sections(key: string): unknown[] {
  const out = outputFor(key);
  const light = out.lightbar!;
  const number = (id: string, label: string, current: number) => ({ id, label, kind: "number", min: 0, max: 255, step: 1, current });
  const trigger = (side: "l2" | "r2", title: string) => {
    const effect = side === "l2" ? out.leftTrigger! : out.rightTrigger!;
    const forces = effect.forces ?? [];
    return {
      title,
      controls: [
        { id: `ds.${side}.mode`, label: "Effect", kind: "choice", current: effect.mode, options: TRIGGER_MODES.map((mode) => ({ value: mode, label: mode })) },
        number(`ds.${side}.f0`, "Start position", forces[0] ?? 0),
        number(`ds.${side}.f1`, "Force / end", forces[1] ?? 0),
        number(`ds.${side}.f2`, "Strength", forces[2] ?? 0),
      ],
    };
  };
  return [
    {
      title: "Lightbar",
      controls: [
        { id: "ds.color", label: "Colour", kind: "color", current: toHex(light.color) },
        { id: "ds.brightness", label: "Brightness", kind: "choice", current: light.brightness, options: ["high", "medium", "low"].map((v) => ({ value: v, label: v })) },
        { id: "ds.players", label: "Player LEDs", kind: "choice", current: light.playerLeds, options: [0, 1, 2, 3, 4].map((v) => ({ value: v, label: String(v) })) },
        { id: "ds.mic", label: "Mute LED", kind: "toggle", current: out.micLed },
      ],
    },
    {
      title: "Rumble",
      controls: [
        number("ds.leftMotor", "Left motor (strong)", out.leftMotor),
        number("ds.rightMotor", "Right motor (weak)", out.rightMotor),
        { id: "ds.stop", label: "Stop rumble", kind: "button", current: null, options: [{ value: true, label: "Stop" }] },
      ],
    },
    trigger("l2", "Left trigger (L2)"),
    trigger("r2", "Right trigger (R2)"),
  ];
}

const tabs = (key: string) => ({
  performance: [],
  buttons: [],
  lighting: null,
  macros: null,
  advanced: [...sections(key), ...(infoSections.get(key) ?? [])],
  controller: true,
});

export async function connectController(info: HidInterfaceInfo) {
  const state = await controllerInput(info);
  const bluetooth = await controllerBluetooth(info);
  const edge = isDualSenseEdge(info.productId);
  const readout = describeKeyboard(info.key, "Sony", {
    brand: "Sony",
    name: info.productString || (edge ? "DualSense Edge" : "DualSense"),
    connectionType: bluetooth ? "Wireless" : "Wired",
    connectionDetail: bluetooth ? "Bluetooth" : "USB",
    firmware: [],
    firmwareVersion: null,
    layout: null,
    serial: null,
    activeProfile: null,
    profileCount: null,
    profileNames: [],
    batteryPercent: state?.battery.level ?? null,
    batteryState: ({ charging: "Charging", full: "Charging (full)", discharging: "Discharging" } as Record<string, string>)[state?.battery.state ?? ""] ?? "Unknown",
    ui: { settingsReady: true },
  });
  infoSections.set(info.key, readout.tabs.advanced);
  await send(info).catch(() => undefined);
  return { ...readout, driver: "Controller", tabs: tabs(info.key) };
}

export async function writeController(info: HidInterfaceInfo, action: string, value: unknown): Promise<unknown> {
  const id = action.replace(/^control:/, "");
  const out = outputFor(info.key);
  const light = out.lightbar!;
  const side = id.startsWith("ds.l2.") ? out.leftTrigger! : id.startsWith("ds.r2.") ? out.rightTrigger! : null;
  let result: unknown = value;
  if (id === "ds.color") light.color = hexColor(value);
  else if (id === "ds.brightness") light.brightness = value as "high" | "medium" | "low";
  else if (id === "ds.players") light.playerLeds = Number(value) as 0 | 1 | 2 | 3 | 4;
  else if (id === "ds.mic") out.micLed = Boolean(value);
  else if (id === "ds.leftMotor") result = out.leftMotor = byte(value);
  else if (id === "ds.rightMotor") result = out.rightMotor = byte(value);
  else if (id === "ds.stop") {
    out.leftMotor = 0;
    out.rightMotor = 0;
    result = { tabs: tabs(info.key) };
  } else if (side && id.endsWith(".mode")) {
    if (!TRIGGER_MODES.includes(value as DualSenseTriggerMode)) throw new Error(`Unknown trigger effect ${value}`);
    side.mode = value as DualSenseTriggerMode;
  } else if (side) {
    const index = Number(id.slice(-1));
    const forces = [...(side.forces ?? [0, 0, 0])];
    forces[index] = byte(value);
    side.forces = forces;
    result = forces[index];
  } else throw new Error(`Unknown controller setting ${id}`);
  await send(info);
  return result;
}

function idsOf(info: HidInterfaceInfo, kind: "inputReports" | "outputReports"): number[] {
  return [...new Set((info.collections ?? []).flatMap((c) => (c[kind] ?? []).map((r) => r.reportId ?? 0)))];
}
