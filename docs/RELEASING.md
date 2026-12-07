# Making a release

The app (**Client**) and the overlay service (**Server**) have separate version numbers and separate
releases. Version numbers: `0.x.0` for bigger changes, `0.x.y` for small fixes.

## Server

1. Set `VERSION` in `service/overlay_service.py` and the image tag in `service/docker-compose.example.yml`.
2. Commit, then tag and push:

   ```
   git tag server-v0.1.1
   git push origin server-v0.1.1
   ```

3. GitHub Actions (`.github/workflows/server-image.yml`) builds the image and publishes
   `ghcr.io/tokenring/matrix-overlay-service:0.1.1` and `:latest`. It refuses to run if the tag and
   `VERSION` disagree.
4. Create the release from that tag, attach `service/docker-compose.example.yml` and `service/.env.example`,
   and say which app versions it works with.

## Client

1. Set the version in `app/src-tauri/tauri.conf.json` and `app/src-tauri/Cargo.toml`.
2. If dependencies changed, regenerate the license list (see `app/tools/gen_licenses.py`).
3. Build the installer: `cargo tauri build` in `app/src-tauri`.
4. Commit, then create the release with tag `client-v0.1.1`, attach the installer as
   `Matrix-Overlay_0.1.1_x64-setup.exe` with its SHA-256 in the notes, mark it **Latest**, and say which
   service versions it needs.
