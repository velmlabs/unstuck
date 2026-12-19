import { useCallback, useEffect, useState, type FormEvent } from 'react';
import type { CloudApi, CloudKeyInfo } from '../cloud-api';
import { errorMessage } from '../state';

export interface KeysProps {
  cloudApi: CloudApi;
  onCopy: (text: string) => Promise<void> | void;
}

export function Keys({ cloudApi, onCopy }: KeysProps) {
  const [keys, setKeys] = useState<CloudKeyInfo[]>([]);
  const [newName, setNewName] = useState('');
  const [createdSecret, setCreatedSecret] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingName, setEditingName] = useState('');
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setKeys(await cloudApi.listKeys());
    } catch (err) {
      setError(errorMessage(err, 'Failed to load keys'));
    }
  }, [cloudApi]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  async function runAction(fn: () => Promise<void>, fallback: string) {
    setError(null);
    try {
      await fn();
      await refresh();
    } catch (err) {
      setError(errorMessage(err, fallback));
    }
  }

  async function handleCreate(e: FormEvent) {
    e.preventDefault();
    const trimmed = newName.trim();
    if (!trimmed) return;
    await runAction(async () => {
      const res = await cloudApi.createKey(trimmed);
      setCreatedSecret(res.key);
      setNewName('');
    }, 'Failed to create key');
  }

  async function handleRename(id: string) {
    const trimmed = editingName.trim();
    if (!trimmed) return;
    await runAction(async () => {
      await cloudApi.updateKey(id, { name: trimmed });
      setEditingId(null);
      setEditingName('');
    }, 'Failed to rename key');
  }

  async function handleToggleAlert(key: CloudKeyInfo) {
    await runAction(() => cloudApi.updateKey(key.id, { canAlert: !key.canAlert }), 'Failed to update key');
  }

  async function handleRevoke(id: string) {
    await runAction(() => cloudApi.revokeKey(id), 'Failed to revoke key');
  }

  return (
    <div className="stack">
      <h1 style={{ margin: 0 }}>API Keys</h1>

      {error ? (
        <div className="error-banner" role="alert">
          {error}
        </div>
      ) : null}

      <section className="card stack">
        <form className="row" onSubmit={(e) => void handleCreate(e)}>
          <input
            className="input"
            placeholder="Key name (e.g. Claude Code)"
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
          />
          <button type="submit" className="btn btn-primary" disabled={!newName.trim()}>
            Create key
          </button>
        </form>

        {createdSecret ? (
          <div className="stack">
            <div className="between">
              <strong>Copy your new API key now — it is only shown once:</strong>
              <button type="button" className="btn" onClick={() => void onCopy(createdSecret)}>
                Copy key
              </button>
            </div>
            <pre className="code-block">{createdSecret}</pre>
          </div>
        ) : null}
      </section>

      <section className="card">
        <table className="table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Prefix</th>
              <th>Can alert</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            {keys.map((k) => (
              <tr key={k.id}>
                <td>
                  {editingId === k.id ? (
                    <div className="row">
                      <input
                        className="input"
                        aria-label="Edit key name"
                        value={editingName}
                        onChange={(e) => setEditingName(e.target.value)}
                      />
                      <button type="button" className="btn btn-primary" onClick={() => void handleRename(k.id)}>
                        Save
                      </button>
                    </div>
                  ) : (
                    k.name
                  )}
                </td>
                <td>{k.prefix}</td>
                <td>
                  <input
                    type="checkbox"
                    aria-label={`Can alert for ${k.name}`}
                    checked={k.canAlert}
                    onChange={() => void handleToggleAlert(k)}
                  />
                </td>
                <td>
                  <div className="row">
                    <button
                      type="button"
                      className="btn"
                      onClick={() => {
                        setEditingId(k.id);
                        setEditingName(k.name);
                      }}
                    >
                      Rename
                    </button>
                    <button type="button" className="btn btn-danger" onClick={() => void handleRevoke(k.id)}>
                      Revoke
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
