import { useEffect, useRef, useState, type HTMLAttributes } from 'react';

/** Less than this is no line of text. */
const HIDDEN_PX = 4;

/** Scrolls what does not fit, and says so for as long as something is below its edge: not every system shows a scroll bar. */
export function ScrollBox({ children, ...box }: HTMLAttributes<HTMLDivElement>) {
  const ref = useRef<HTMLDivElement>(null);
  const [hasMore, setHasMore] = useState(false);
  useEffect(() => {
    const el = ref.current!;
    const look = () => setHasMore(el.scrollHeight - el.clientHeight - el.scrollTop > HIDDEN_PX);
    look();
    el.addEventListener('scroll', look);
    // A picture gets its size when it is loaded.
    el.addEventListener('load', look, true);
    window.addEventListener('resize', look);
    return () => {
      el.removeEventListener('scroll', look);
      el.removeEventListener('load', look, true);
      window.removeEventListener('resize', look);
    };
  }, [children]);
  return (
    <div className="scroll-box">
      <div ref={ref} {...box}>
        {children}
      </div>
      {hasMore ? (
        <span className="cu-more" aria-hidden="true">
          More below
        </span>
      ) : null}
    </div>
  );
}
