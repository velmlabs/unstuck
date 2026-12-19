// Default self-hosted entry: agent keys from the AGENT_KEYS secret (or RELAY_OPEN=1 for local testing).
import { createRelayWorker } from './worker';

const relay = createRelayWorker({ onEvent: (e) => console.log(JSON.stringify(e)) });

export default { fetch: relay.fetch } satisfies ExportedHandler<import('./worker').RelayEnv>;
export const RelaySessionDO = relay.RelaySessionDO;
export const DesktopHubDO = relay.DesktopHubDO;
export { closeDesktopHub, createRelayWorker, type DesktopCloseTarget, type RelayEnv, type RelayWorkerOptions } from './worker';
