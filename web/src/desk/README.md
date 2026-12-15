The app's own pages (Proxmox, server management) run in the web app
unchanged; web/vite.config.ts points the app modules they import here
instead: `invoke` goes to the WebAssembly sessions in ../lib/https.ts, and
toasts, tabs and the session actions go to the web app's own.
