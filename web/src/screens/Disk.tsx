import { useState } from "react";
import { nameOf } from "../files";
import { getState, openFolder, useApp } from "../state";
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

const NONE: string[] = [];
const TABS = { browse: Browse, analyze: Analyze, clean: CleanUp };

export function Disk() {
  const pc = useApp((s) => s.pc);
  return <DiskOf key={pc} />;
}
function DiskOf() {
  const [tab, setTab] = useState<keyof typeof TABS>("browse");
  // The folder is in the address, so the back button and links reach it.
  const folder = useApp((s) => s.folder);
  const [chosen, setChosen] = useState<Place>(() => {
    const { file } = getState();
    return { folder, selected: file ? [nameOf(file)] : [] };
  });
  const place = chosen.folder === folder ? chosen : { folder, selected: NONE };
  const setPlace = (to: Place) => {
    setChosen(to);
    if (to.folder !== folder) openFolder(to.folder);
  };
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
