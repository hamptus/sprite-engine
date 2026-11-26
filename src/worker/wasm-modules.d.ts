// Wrangler bundles `.wasm` imports as compiled modules (the default CompiledWasm rule).
declare module '*.wasm' {
  const module: WebAssembly.Module;
  export default module;
}
