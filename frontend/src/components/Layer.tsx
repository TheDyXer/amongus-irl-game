import type { ComponentProps } from 'react';

function openModal(el: HTMLDialogElement | null) {
  el?.showModal();
  return () => el?.close();
}

/** A modal layer; its look comes from `className`. Escape and the phone's back gesture close it too. */
export function Layer({ onClose, ...rest }: ComponentProps<'dialog'> & { onClose: () => void }) {
  // The event comes late: when StrictMode mounts twice, the layer is open again by then.
  return <dialog ref={openModal} onClose={(e) => e.currentTarget.open || onClose()} {...rest} />;
}
