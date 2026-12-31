import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

// Why: side-effect import initializes i18next before App renders so the first paint is already translated.
import "@/i18n";
import App from "./App.tsx";
import "./index.css";

const root = document.getElementById("root");
if (!root) throw new Error("#root is missing in index.html");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
