# Running the server

You need a Linux server with a public IP address, Docker, and a domain pointing to it.

1. Open these ports: TCP 80, 443, 3478 and UDP 3478, 49160-49400.
2. In `deploy/`, copy `.env.example` to `.env` and fill it in.
3. Start it:

   ```sh
   docker compose up -d --build
   curl https://YOUR_DOMAIN/healthz   # prints: ok
   ```

4. Create a token to register your first computer. It works once, for 24 hours:

   ```sh
   docker compose exec server srd-server enrol
   ```

Later devices register through the QR code shown on a paired computer.

**Lost or stolen device:** remove it on each computer that it was paired with, then here:

```sh
docker compose exec server srd-server devices
docker compose exec server srd-server remove ID
```

**Bandwidth:** when two devices cannot connect directly, video passes through this
server in both directions. Allow about 10 Mbit/s each way per relayed session.

**Backups:** the `data` volume holds registered devices. If you lose it, every device has
to be registered again. It contains no keys that could open a session.
