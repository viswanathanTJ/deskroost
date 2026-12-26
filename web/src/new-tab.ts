// Opens an address of DeskRoost in a tab of the browser.

/** False when the browser does not allow it. */
export function newTab(address: string): boolean {
  // Without an opener, Chrome gives the address to the installed app, in a window of its own.
  const tab = window.open(address, "_blank");
  // A page among the files must not reach this one.
  if (tab) tab.opener = null;
  return !!tab;
}
type Click = Pick<MouseEvent, "ctrlKey" | "metaKey" | "shiftKey" | "preventDefault"> & { currentTarget: HTMLAnchorElement };
/** For a link with `target="_blank"`. With a key held the browser does the right thing itself. */
export function inTab(e: Click) {
  const { href, origin } = e.currentTarget;
  if (origin === location.origin && !e.ctrlKey && !e.metaKey && !e.shiftKey && newTab(href)) e.preventDefault();
}
