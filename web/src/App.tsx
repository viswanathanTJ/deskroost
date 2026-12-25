import { followFocus } from "./nav";
import { Update } from "./Update";
import { useEffect, useLayoutEffect, useState } from "react";
import { nameOf, shown } from "./files";
import { Login } from "./Login";
import { handleKey, onOverlay, type Overlay } from "./keys";
import { Cheat, GoTo, Palette, More, PcMenu, ThemeMenu, Vitals } from "./menus";
import { Install } from "./Install";
import { KeyList } from "./KeyList";
import { NewTerminal } from "./NewTerminal";
import { NewChat } from "./NewChat";
import { PowerBar } from "./powerParts";
import { Alerts } from "./screens/Alerts";
import { Chats } from "./screens/Chats";
import { FileView } from "./screens/disk/FileView";
import { Disk } from "./screens/Disk";
import { Power } from "./screens/Power";
import { Remote } from "./screens/Remote";
import { Resources } from "./screens/Resources";
import { Settings } from "./screens/Settings";
import { Terminal } from "./screens/Terminal";
import { Usage } from "./screens/Usage";
import { Navigation, StatusBar, TopBar } from "./shell";
import { TabSearch } from "./TabSearch";
import { type Look, type Screen, SCREENS, useApp, useCurrentPc, waitingIn, currentText } from "./state";
import { NewsCards } from "./News";
import { Toasts } from "./ui";

const VIEW: Record<Screen, () => React.ReactNode> = {
  terminal: Terminal,
  chats: Chats,
  resources: Resources,
  disk: Disk,
  remote: Remote,
  usage: Usage,
  alerts: Alerts,
  power: Power,
  settings: Settings,
};

export type Menu = { kind: "pcs" | "theme" | "vitals" | "more"; at: HTMLElement } | null;

export function App() {
  const auth = useApp((s) => s.auth);
  useLook();
  return (
    <>
      {auth === "ready" ? (
        <Main />
      ) : auth === "unknown" ? (
        <main className="login">
          <p className="mut">Connecting to the hub…</p>
        </main>
      ) : (
        <Login setup={auth === "setup"} key={auth} />
      )}
      <Toasts>{auth === "ready" && <NewsCards />}</Toasts>
      <Update />
    </>
  );
}

function Main() {
  const screen = useApp((s) => s.screen);
  const file = useApp((s) => s.file);
  const [overlay, setOverlay] = useState<Overlay>(null);
  const [menu, setMenu] = useState<Menu>(null);
  const close = () => {
    setOverlay(null);
    setMenu(null);
  };
  useEffect(() => {
    onOverlay((next) => {
      setMenu(null);
      setOverlay(next);
    });
    addEventListener("keydown", handleKey, true);
    return () => removeEventListener("keydown", handleKey, true);
  }, []);
  useEffect(followFocus, []);
  const View = VIEW[screen];
  return (
    <div id="app">
      <a className="skip" href="#main" onClick={(e) => {
        e.preventDefault();
        document.getElementById("main")?.focus();
      }}>
        Skip to content
      </a>
      <TopBar open={setMenu} />
      <Navigation letters={overlay === "goto"} open={setMenu} />
      <main id="main" tabIndex={-1}>
        <View />
      </main>
      <StatusBar />
      <PowerBar />
      {file && <FileView path={file} />}
      {overlay === "palette" && <Palette onClose={close} />}
      {overlay === "cheat" && <Cheat onClose={close} />}
      {overlay === "tabs" && <TabSearch onClose={close} />}
      {overlay === "vitals" && <Vitals onClose={close} />}
      {overlay === "install" && <Install onClose={close} />}
      {overlay === "keys" && <KeyList />}
      {overlay === "goto" && <GoTo onClose={close} />}
      {overlay === "newchat" && <NewChat onClose={close} />}
      {overlay === "newterm" && <NewTerminal onClose={close} />}
      {menu?.kind === "pcs" && <PcMenu at={menu.at} onClose={close} onTheme={() => setMenu({ kind: "theme", at: menu.at })} />}
      {menu?.kind === "theme" && <ThemeMenu at={menu.at} onClose={close} />}
      {menu?.kind === "more" && <More onClose={close} />}
      {menu?.kind === "vitals" && <Vitals at={menu.at} onClose={close} />}
    </div>
  );
}

const lightDevice = matchMedia("(prefers-color-scheme: light)");
export const themeOf = (look: Look) =>
  look.theme === "system" ? (lightDevice.matches ? look.light : look.dark) : look.theme;

/** Puts theme, sizes and layout on the page, and the PC, the page and the waiting count in the title. */
function useLook() {
  const look = useApp((s) => s.look);
  const phone = useApp((s) => s.phone);
  // Resources has a list of its own, so there the sidebar gives way.
  const tight = useApp((s) => s.narrow || s.screen === "resources" || s.screen === "chats");
  const waiting = useApp((s) => Object.values(s.data).reduce((n, d) => n + waitingIn(d.chats).length, 0));
  useLayoutEffect(() => {
    const root = document.documentElement;
    const apply = () => {
      root.dataset.theme = themeOf(look);
      const bar = getComputedStyle(root).getPropertyValue("--bar");
      document.querySelector('meta[name="theme-color"]')?.setAttribute("content", bar);
    };
    apply();
    root.classList.toggle("phone", phone);
    root.classList.toggle("compact", look.density === "compact" && !phone);
    root.classList.toggle("railc", !phone && (look.rail === "auto" ? tight : look.rail === "icons"));
    root.style.setProperty("--fs", `${look.ui}px`);
    root.style.setProperty("--fs2", `${Math.max(13, look.ui - 2)}px`);
    root.style.setProperty("--term-fs", `${currentText().term}px`);
    lightDevice.addEventListener("change", apply);
    return () => lightDevice.removeEventListener("change", apply);
  }, [look, phone, tight]);
  useEffect(() => {
    // iOS does not shrink the page for its keyboard.
    const view = visualViewport;
    const fit = () => document.documentElement.style.setProperty("--vvh", `${view?.height ?? innerHeight}px`);
    fit();
    view?.addEventListener("resize", fit);
    return () => view?.removeEventListener("resize", fit);
  }, []);
  const file = useApp((s) => s.file);
  const screen = useApp((s) => s.screen);
  const pc = useCurrentPc()?.name;
  useEffect(() => {
    const page = file ? shown(nameOf(file)) : SCREENS.find((s) => s.id === screen)?.label;
    // Before the login no PC is known.
    document.title = `${waiting ? `(${waiting}) ` : ""}${pc ? `${pc} - ${page}` : "DeskRoost"}`;
  }, [waiting, file, pc, screen]);
}
