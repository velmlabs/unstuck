export type SetupFocus = 'all' | 'browser' | 'connect' | 'control';

/** The path an agent takes to this computer's Chrome. Each step of the setup guide lights its own part. */
export function SetupScene({ focus, relay, computerName, live }: { focus: SetupFocus; relay: string; computerName: string; live: boolean }) {
  const part = (...lit: SetupFocus[]) => `scene-part${focus === 'all' || lit.includes(focus) ? '' : ' scene-dim'}`;
  const name = computerName.length > 26 ? `${computerName.slice(0, 25)}…` : computerName;
  return (
    <svg className={`setup-scene${live ? ' scene-live' : ''}`} viewBox="0 0 840 236" role="img" aria-labelledby="setup-scene-title">
      <title id="setup-scene-title">
        {`Your agent sends encrypted browser commands through ${relay} to Unstuck Desktop on ${computerName}, which drives a separate Chrome window. Your own Chrome is not used.`}
      </title>

      {/* The agent, wherever it runs */}
      <g className={part('connect')}>
        <rect className="scene-card" x="12" y="48" width="190" height="132" rx="12" />
        <circle cx="28" cy="64" r="3.5" fill="#ef4444" />
        <circle cx="40" cy="64" r="3.5" fill="#f59e0b" />
        <circle cx="52" cy="64" r="3.5" fill="#22c55e" />
        <text className="scene-code" x="26" y="94"><tspan className="scene-accent">await</tspan> unstuck</text>
        <text className="scene-code" x="26" y="111">  .remoteBrowser()</text>
        <rect className="scene-bar" x="26" y="128" width="118" height="6" rx="3" />
        <rect className="scene-bar" x="26" y="142" width="84" height="6" rx="3" />
        <text className="scene-label" x="107" y="204">Your agent</text>
        <text className="scene-note" x="107" y="221">server, CI or another laptop</text>
      </g>

      {/* The relay in between */}
      <g className={part('connect')}>
        <path className="scene-wire" d="M206 114 H286" />
        <path className="scene-wire" d="M406 114 H486" />
        <path className="scene-card" d="M318 146 a27 27 0 0 1 -4 -53 a36 36 0 0 1 68 -10 a32 32 0 0 1 -4 63 z" />
        <rect x="333" y="108" width="28" height="22" rx="4" fill="#22c55e" />
        <path d="M339 108 v-6 a8 8 0 0 1 16 0 v6" fill="none" stroke="#22c55e" strokeWidth="3.5" />
        <circle cx="347" cy="119" r="3" fill="#04140a" />
        <text className="scene-label" x="346" y="204">{relay === 'your relay' ? 'Your relay' : relay}</text>
        <text className="scene-note" x="346" y="221">passes encrypted commands on</text>
      </g>

      {/* This computer: the agent's Chrome, and the person's own Chrome behind it */}
      <g>
        <g className={part('browser', 'control')}>
          <rect className="scene-card" x="490" y="12" width="338" height="168" rx="14" />
          <text className="scene-note scene-start" x="506" y="33">Unstuck Desktop</text>
          <text className="scene-label" x="659" y="204">{name}</text>
          <text className="scene-note" x="659" y="221">your logins and your connection stay here</text>
        </g>
        <g className={`${part('browser')} scene-own`}>
          <rect className="scene-window" x="700" y="46" width="114" height="92" rx="8" />
          <rect className="scene-tabs" x="700" y="46" width="114" height="20" rx="8" />
          <text className="scene-note" x="757" y="60">Your Chrome</text>
          <text className="scene-note" x="757" y="104">not used</text>
        </g>
        <g className={part('browser', 'control')}>
          <rect className="scene-window scene-agent" x="506" y="46" width="180" height="120" rx="8" />
          <rect className="scene-tabs" x="507" y="47" width="178" height="21" rx="7" />
          <circle cx="520" cy="57.5" r="4" fill="#22c55e" />
          <text className="scene-note scene-start scene-strong" x="530" y="61">Agent browser</text>
          <rect className="scene-bar" x="520" y="80" width="150" height="8" rx="4" />
          <rect className="scene-bar" x="520" y="98" width="70" height="52" rx="5" />
          <rect className="scene-bar" x="600" y="98" width="70" height="8" rx="4" />
          <rect className="scene-bar" x="600" y="114" width="54" height="8" rx="4" />
          <path className="scene-cursor" d="M640 132 l0 17 l4.5 -4 l3 7 l3.5 -1.5 l-3 -7 l6 -0.5 z" />
        </g>
      </g>

      {/* A check only a person can solve */}
      {focus === 'control' ? (
        <g className="scene-popup">
          <rect className="scene-needs" x="600" y="84" width="206" height="84" rx="10" />
          <circle cx="616" cy="103" r="4" fill="#f59e0b" />
          <text className="scene-note scene-start scene-strong" x="626" y="107">Your agent needs you</text>
          <text className="scene-note scene-start" x="616" y="125">Verify you&apos;re human</text>
          <rect x="616" y="136" width="52" height="20" rx="6" fill="#22c55e" />
          <text className="scene-note" x="642" y="150" style={{ fill: '#04140a', fontWeight: 600 }}>Done</text>
        </g>
      ) : null}
    </svg>
  );
}
