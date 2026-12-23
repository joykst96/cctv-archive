import { createContext, use } from "react";
import type { Viewer } from "../state/Viewer.ts";
import { useStore } from "../state/store.ts";

export const ViewerContext = createContext<Viewer | null>(null);

export function useViewer(): Viewer {
  const viewer = use(ViewerContext);
  if (!viewer) throw new Error("ViewerContext가 없다");
  return viewer;
}

export type ViewerState = ReturnType<Viewer["store"]["get"]>;
export const useViewerState = <U,>(pick: (s: ViewerState) => U): U => useStore(useViewer().store, pick);
