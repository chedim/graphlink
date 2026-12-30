# graphlink-meet-api

Google Meet REST API v2 as a graph on a GraphLink seat: `meetapi::Space`, `Search`, `Conference` and `Transcript` entities. Credentials are the vault secrets `google-client-id`, `google-client-secret`, `google-refresh-token`. The reference is `docs/meet-api.md` of the workspace. Not run against real Google.

```
graphlink-meet-api serve --peer meetapi --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
```
