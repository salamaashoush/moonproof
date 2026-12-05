/**
 * A Bun preload for scripts that import the playground's barq packages:
 * barq compiles its components' `.tsx` itself, as Vite's plugin does in the
 * page, so Bun's own JSX transform must not see them.
 */
import { plugin } from "bun";
import { compilerLoader } from "@barqjs/vite/internal";

plugin(compilerLoader());
