import React, { useId, useState } from 'react';

export interface XRaySubmitFormProps {
  sourcePage: string;
  compact?: boolean;
}

type SubmitState = 'idle' | 'submitting' | 'success' | 'error';

export const XRaySubmitForm: React.FC<XRaySubmitFormProps> = ({
  sourcePage,
  compact = false,
}) => {
  const idPrefix = useId();
  const [repoUrl, setRepoUrl] = useState('');
  const [email, setEmail] = useState('');
  const [note, setNote] = useState('');
  const [website, setWebsite] = useState('');
  const [state, setState] = useState<SubmitState>('idle');
  const [errorMsg, setErrorMsg] = useState('');
  const [submittedUrl, setSubmittedUrl] = useState('');

  const handleSubmit = async (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmedRepo = repoUrl.trim();
    if (!trimmedRepo) {
      setState('error');
      setErrorMsg('Enter a public GitHub or GitLab repository URL (or org/repo).');
      return;
    }

    setState('submitting');
    setErrorMsg('');

    try {
      const res = await fetch('/api/xray-submit', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          repoUrl: trimmedRepo,
          email: email.trim(),
          note: note.trim(),
          website,
          sourcePage,
        }),
      });

      const data = (await res.json().catch(() => ({}))) as {
        ok?: boolean;
        repoUrl?: string;
        error?: string;
      };

      if (!res.ok || !data.ok) {
        setState('error');
        setErrorMsg(
          data.error || 'Could not submit right now. Please try again in a moment.',
        );
        return;
      }

      setSubmittedUrl(data.repoUrl || trimmedRepo);
      setRepoUrl('');
      setEmail('');
      setNote('');
      setState('success');
    } catch {
      setState('error');
      setErrorMsg('Network error while submitting. Please try again.');
    }
  };

  return (
    <section
      id="submit-repo"
      className={`xray-submit-card${compact ? ' xray-submit-card--compact' : ''}`}
      aria-labelledby={`${idPrefix}-title`}
    >
      <div className="xray-submit-head">
        <span className="blog-card-section blog-card-section--xray">Architecture X-Ray</span>
        <h2 id={`${idPrefix}-title`} className="xray-submit-title">
          Submit a repo for X-Ray
        </h2>
        <p className="xray-submit-desc">
          Send a public GitHub or GitLab repository you want dissected. We index it locally with
          CodeExplorer and publish the dependency graph, structural findings, and CI gates.
        </p>
      </div>

      {state === 'success' ? (
        <div className="xray-submit-success" role="status">
          <p className="xray-submit-success-text">
            Received <code>{submittedUrl}</code>. It is in the X-Ray queue.
          </p>
          <button
            type="button"
            className="btn xray-submit-reset"
            onClick={() => {
              setState('idle');
              setSubmittedUrl('');
            }}
          >
            Submit another repo
          </button>
        </div>
      ) : (
        <form className="xray-submit-form" onSubmit={handleSubmit} noValidate>
          <div className="xray-hp" aria-hidden="true">
            <label htmlFor={`${idPrefix}-website`}>Website</label>
            <input
              id={`${idPrefix}-website`}
              name="website"
              type="text"
              tabIndex={-1}
              autoComplete="off"
              value={website}
              onChange={(e) => setWebsite(e.target.value)}
            />
          </div>

          <div className="xray-submit-row">
            <div className="xray-field">
              <label htmlFor={`${idPrefix}-repo`} className="xray-label">
                Repository URL
              </label>
              <input
                id={`${idPrefix}-repo`}
                name="repoUrl"
                type="url"
                required
                className="xray-input"
                placeholder="https://github.com/org/repo or org/repo"
                value={repoUrl}
                onChange={(e) => setRepoUrl(e.target.value)}
                disabled={state === 'submitting'}
              />
            </div>

            <div className="xray-field">
              <label htmlFor={`${idPrefix}-email`} className="xray-label">
                Your email <span className="xray-optional">(optional, to notify you)</span>
              </label>
              <input
                id={`${idPrefix}-email`}
                name="email"
                type="email"
                className="xray-input"
                placeholder="you@company.com"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
                disabled={state === 'submitting'}
              />
            </div>
          </div>

          <div className="xray-submit-bottom">
            <div className="xray-field xray-field--grow">
              <label htmlFor={`${idPrefix}-note`} className="xray-label">
                What should we inspect? <span className="xray-optional">(optional)</span>
              </label>
              <input
                id={`${idPrefix}-note`}
                name="note"
                type="text"
                maxLength={1000}
                className="xray-input"
                placeholder="Suspected layer leaks, god modules, unfinished migrations..."
                value={note}
                onChange={(e) => setNote(e.target.value)}
                disabled={state === 'submitting'}
              />
            </div>

            <button
              type="submit"
              className="btn btn-primary xray-submit-btn"
              disabled={state === 'submitting'}
            >
              {state === 'submitting' ? 'Submitting...' : 'Submit repo'}
            </button>
          </div>

          {state === 'error' && errorMsg && (
            <p className="xray-submit-error" role="alert">
              {errorMsg}
            </p>
          )}
        </form>
      )}
    </section>
  );
};
