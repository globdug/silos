// WebKitGTK gives a page nothing when files are dropped from the desktop:
// `dataTransfer.files` is empty and so is the URI list (webkit bug 323277). It
// does fill an <input type=file>, so the empty drop is held back, the files are
// fetched through one (the native side picks them, see file_drop.rs) and the
// page then gets a drop that carries them.
(function () {
  let pending = null;

  addEventListener('drop', (event) => {
    // Looked up late: the native side registers it after this script runs.
    const native = window.webkit?.messageHandlers?.silosFileDrop;
    const data = event.dataTransfer;
    if (!native) return;
    if (!event.isTrusted || !data || data.files.length) return;
    if (!data.types.includes('text/uri-list') && !data.types.includes('Files')) return;
    // A link or image dragged around can be read; a local file can't.
    if (data.getData('text/uri-list')) return;
    const target = event.composedPath()[0];
    // A file field takes the files by itself.
    if (target && target.tagName === 'INPUT' && target.type === 'file') return;

    event.preventDefault();
    event.stopImmediatePropagation();
    const { clientX, clientY, screenX, screenY, ctrlKey, shiftKey, altKey, metaKey } = event;
    pending = { target, init: { clientX, clientY, screenX, screenY, ctrlKey, shiftKey, altKey, metaKey } };
    native.postMessage('');
  }, true);

  function deliver(files) {
    if (!pending) return;
    const { target, init } = pending;
    pending = null;
    const transfer = new DataTransfer();
    for (const file of files) transfer.items.add(file);
    const element = target.isConnected ? target : document.elementFromPoint(init.clientX, init.clientY);
    if (!element) return;
    element.dispatchEvent(new DragEvent('drop', {
      ...init, bubbles: true, cancelable: true, composed: true, dataTransfer: transfer,
    }));
  }

  // Called by the native side once it holds the dropped paths.
  Object.defineProperty(window, '__silosPickDroppedFiles', {
    value() {
      const input = document.createElement('input');
      input.type = 'file';
      input.multiple = true;
      input.addEventListener('change', () => deliver(input.files), { once: true });
      input.click();
    },
  });
})();
