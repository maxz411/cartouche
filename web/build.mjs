// Builds the map to WebAssembly in pkg/, where cartouche.js loads it. `--dev` skips optimising.
// Needs the wasm32-unknown-unknown target and a wasm-bindgen of the version in Cargo.lock.
import { execFileSync } from "node:child_process";

const profile = process.argv.includes("--dev") ? "debug" : "release";
const run = (command, args) => execFileSync(command, args, { cwd: import.meta.dirname, stdio: "inherit" });

run("cargo", [
  "build",
  "--locked",
  "--package",
  "cartouche-web",
  "--target",
  "wasm32-unknown-unknown",
  ...(profile === "release" ? ["--release"] : []),
]);
run("wasm-bindgen", [
  "--target",
  "web",
  "--out-dir",
  "pkg",
  `../target/wasm32-unknown-unknown/${profile}/cartouche_web.wasm`,
]);
