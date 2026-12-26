(post) => {
  window.print = () => post("print");
  // `document.execCommand("print")`, in any letter case, reaches the engine's own print (its preview or dialog). The
  // name is read once and the same string passed on, and the functions used are taken now, so a page's `toString`
  // or its later changes to `String` or `Reflect` cannot turn a "print" into the engine's call. Other commands go to
  // the original with their arguments.
  const apply = Reflect.apply;
  const str = String;
  const lower = String.prototype.toLowerCase;
  const exec = Document.prototype.execCommand;
  Document.prototype.execCommand = function (name, showUi, value) {
    const command = str(name);
    if (apply(lower, command, []) === "print") {
      post("print");
      return true;
    }
    return apply(exec, this, [command, showUi, value]);
  };
}
