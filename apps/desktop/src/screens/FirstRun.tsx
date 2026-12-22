import { useState, type ReactNode } from "react";
import { buildConnectSnippet } from "../state";

export interface FirstRunProps {
  computerName: string;
  /** Shown above the steps, e.g. when the engine is not running. */
  notice?: ReactNode;
  onOpenAgentBrowser: () => Promise<void> | void;
  onCopy: (text: string) => Promise<void> | void;
  onContinue: () => void;
}

export function FirstRun({
  computerName,
  notice,
  onOpenAgentBrowser,
  onCopy,
  onContinue,
}: FirstRunProps) {
  const [copied, setCopied] = useState(false);
  const snippet = buildConnectSnippet(computerName);
  const combined = `${snippet.js}\n\n# CLI\n${snippet.cli}`;

  async function handleCopy() {
    await onCopy(combined);
    setCopied(true);
  }

  return (
    <div className="onboarding-page">
      <main className="auth-shell onboarding-card">
        <div className="card stack">
          <h1 style={{ margin: 0 }}>Set up your Agent browser</h1>
          {notice}

          <section className="stack">
            <h2 style={{ margin: 0, fontSize: 16 }}>
              1. Open the Agent browser and log in to the sites your agents need
            </h2>
            <p className="muted" style={{ margin: 0 }}>
              Your logins stay inside an isolated Chrome profile on this
              computer.
            </p>
            <div>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void onOpenAgentBrowser()}
              >
                Open the Agent browser
              </button>
            </div>
          </section>

          <section className="stack">
            <div className="between">
              <h2 style={{ margin: 0, fontSize: 16 }}>
                2. Your agents can now connect
              </h2>
              <button
                type="button"
                className="btn"
                onClick={() => void handleCopy()}
              >
                {copied ? "Copied" : "Copy"}
              </button>
            </div>
            <pre className="code-block">{snippet.js}</pre>
            <pre className="code-block">{snippet.cli}</pre>
          </section>

          <div className="row" style={{ justifyContent: "flex-end" }}>
            <button
              type="button"
              className="btn btn-primary"
              onClick={onContinue}
            >
              Continue to Hub
            </button>
          </div>
        </div>
      </main>
    </div>
  );
}
