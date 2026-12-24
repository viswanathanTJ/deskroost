import { useState } from "react";
import { nameOf, parentOf } from "../files";
import { getState, useApp } from "../state";
import { Segments } from "../ui";
import { Browse } from "./disk/Browse";
import { Analyze, CleanUp } from "./disk/Space";

/** Folder and selection carry over between the tabs. */
export interface Place {
  /** Absolute. `null` is the home folder. */
  folder: string | null;
  /** Names inside `folder`, not full paths. */
  selected: string[];
}
export interface DiskTab {
  place: Place;
  setPlace(place: Place): void;
  show(tab: "browse" | "analyze" | "clean"): void;
}

const TABS = { browse: Browse, analyze: Analyze, clean: CleanUp };

export function Disk() {
  const pc = useApp((s) => s.pc);
  return <DiskOf key={pc} />;
}
function DiskOf() {
  const [tab, setTab] = useState<keyof typeof TABS>("browse");
  const [place, setPlace] = useState<Place>(() => {
    // The page began with the link of a file: its folder waits behind it.
    const { file } = getState();
    return file ? { folder: parentOf(file), selected: [nameOf(file)] } : { folder: null, selected: [] };
  });
  const Tab = TABS[tab];
  return (
    <>
      <div className="shead">
        <h1 className="only-d">Disk</h1>
        <Segments<keyof typeof TABS>
          label="View"
          value={tab}
          options={[
            ["browse", "Browse"],
            ["analyze", "Analyze"],
            ["clean", "Clean up"],
          ]}
          onChange={setTab}
        />
      </div>
      <Tab place={place} setPlace={setPlace} show={setTab} />
    </>
  );
}
