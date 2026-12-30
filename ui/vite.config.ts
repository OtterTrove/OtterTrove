import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { Agent } from "node:http";

export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    proxy: {
      "/api": {
        target: "http://127.0.0.1:8765",
        configure(proxy) {
          proxy.on("proxyReq", (out, req) => {
            // Preserve the actual peer boundary if Vite is exposed on the LAN.
            if (
              !["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(
                req.socket.remoteAddress ?? "",
              )
            ) {
              out.removeHeader("x-ottertrove-local");
              out.setHeader(
                "x-forwarded-for",
                req.socket.remoteAddress ?? "unknown",
              );
            }
          });
        },
        // Do not reuse sockets closed by the engine between development requests.
        agent: new Agent({ keepAlive: false }),
      },
    },
  },
  build: { target: "es2022" },
});
