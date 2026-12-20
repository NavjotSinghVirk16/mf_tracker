# MF Tracker — Self-Hosted Indian Mutual Fund Portfolio & Tax Tracker

A lightweight, encrypted Indian mutual fund portfolio tracker built in Rust with:
- Automated nightly AMFI NAV sync (`11:15 PM IST`)
- CAMS & KFintech Consolidated Account Statement (CAS) PDF parser
- FIFO Capital Gains (`Sec 111A` / `Sec 112A`) & ₹1.25L LTCG Tax-Harvesting calculator
- Daily portfolio valuation ledger export (`.xlsx`) with rolling XIRR
- Interactive dual-axis performance chart & mobile-first Web UI
- Per-user SQLCipher AES-256 encrypted databases

---

## Quick Start with Docker

### Option A: Download Setup Files Using `curl`

```bash
mkdir -p mf_tracker && cd mf_tracker

curl -fssL https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/Dockerfile -o Dockerfile
curl -fssL https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/docker-compose.yml -o docker-compose.yml
curl -fssL https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/sample.env -o .env
```

### Option B: Download Setup Files Using `wget`

```bash
mkdir -p mf_tracker && cd mf_tracker

wget -qO Dockerfile https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/Dockerfile 
wget -qO docker-compose.yml https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/docker-compose.yml
wget -qO .env https://raw.githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/sample.env
```

---

## Configure & Start

1. **Edit `.env`** and set a strong `ADMIN_USER` and `ADMIN_PASSWORD` (used to encrypt `auth.db`):
   ```bash
   nano .env
   ```
   *(Optional)* Update the `./data:/data` volume path in `docker-compose.yml` to point to a local disk directory on your host (avoid network/SMB mounts for SQLite).

2. **Build and launch the container**:
   ```bash
   docker compose build --no-cache
   docker compose up -d
   ```

3. **Open the Web UI**:
   Navigate to `http://<your-server-ip>:8077` in your browser, register your vault user account, and upload your CAMS/KFintech CAS PDF.

---

## Updating to a Newer Release

When a new release binary is published on GitHub Releases:

```bash
docker compose build --no-cache
docker compose up -d
```
