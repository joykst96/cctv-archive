import { createRoot } from "react-dom/client";
import { Viewer } from "./state/Viewer.ts";
import "./styles/viewer.css";
import { App } from "./ui/App.tsx";

createRoot(document.getElementById("root")!).render(<App viewer={new Viewer()} />);
