// Tells zerorgb which process owns the focused window, for its automatic profiles.
const PATH = '/dev/zerorgb/Foreground';
const INTERFACE = `<node>
  <interface name="dev.zerorgb.Foreground">
    <method name="Get"><arg type="i" direction="out" name="pid"/></method>
    <signal name="Changed"><arg type="i" direction="out" name="pid"/></signal>
  </interface>
</node>`;

class Foreground {
    enable() {
        this._dbus = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this._dbus.export(Gio.DBus.session, PATH);
        this._focus = global.display.connect('notify::focus-window', () => this._emit(this.Get()));
        this._emit(this.Get());
    }

    disable() {
        global.display.disconnect(this._focus);
        this._emit(-1);
        this._dbus.flush();
        this._dbus.unexport();
        this._dbus = null;
    }

    // 0: no window has the focus.
    Get() {
        return Math.max(global.display.focus_window?.get_pid() ?? 0, 0);
    }

    _emit(pid) {
        this._dbus.emit_signal('Changed', new GLib.Variant('(i)', [pid]));
    }
}
