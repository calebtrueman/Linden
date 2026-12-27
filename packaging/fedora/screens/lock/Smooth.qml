// The lock screen of the session of Smooth. The locker of Plasma shows it, checks the password and keeps everybody
// else out.
import QtQuick
import QtCore
import org.kde.kscreenlocker as Locker
import org.kde.plasma.private.keyboardindicator as Indicator
import org.kde.plasma.private.sessions
import "Words.js" as Words

Item {
    id: root

    signal clearPassword()

    implicitWidth: 800
    implicitHeight: 600

    /// Let in without having been asked for anything: then nobody has said yet that they are there.
    property bool allowed: false
    readonly property bool mine: PasswordSync.owner === root

    onClearPassword: { face.password = ""; PasswordSync.password = ""; }

    function say(text, bad) {
        if (!root.mine && (PasswordSync.owner !== null || !display.active)) return;
        face.message = text;
        face.bad = bad;
        if (text !== "") {
            face.open = true;
            quiet.restart();
        }
    }
    /// Another display has taken over.
    function hand() { face.open = false; }
    function send(password) {
        if (PasswordSync.asked && !reply.running) {
            PasswordSync.asked = false;
            PasswordSync.waiting = null;
            authenticator.respond(password);
        } else {
            PasswordSync.waiting = password;
            authenticator.startAuthenticating();
        }
    }
    function question() {
        if (!root.mine) return;
        PasswordSync.asked = true;
        // It can take an answer only after it has finished asking.
        if (PasswordSync.waiting !== null) reply.restart();
        else face.busy = false;
    }
    Timer { id: reply; interval: 40; onTriggered: if (PasswordSync.waiting !== null) root.send(PasswordSync.waiting) }
    Timer { id: quiet; interval: 5000; onTriggered: face.message = "" }

    SessionManagement { id: session }
    Connections {
        target: session
        function onAboutToSuspend() { root.clearPassword(); }
    }
    Indicator.KeyState { id: capsLock; key: Qt.Key_CapsLock }

    Connections {
        target: authenticator
        function onFailed(kind) {
            // Of the finger or the card, which say so themselves.
            if (kind != 0 || !root.mine) return;
            PasswordSync.asked = false;
            face.busy = false;
            PasswordSync.password = "";
            face.wrong();
            root.say(Words.tr("That is not the right password"), true);
            authenticator.startAuthenticating();
        }
        function onSucceeded() {
            // Ends what else is waiting for an answer.
            authenticator.stopAuthenticating();
            if (authenticator.hadPrompt) {
                Qt.quit();
            } else {
                root.allowed = true;
                face.busy = false;
                if (root.mine || display.active) face.open = true;
            }
        }
        function onInfoMessageChanged() { root.say(authenticator.infoMessage, false); }
        function onErrorMessageChanged() { root.say(authenticator.errorMessage, true); }
        function onPromptForSecretChanged() { root.question(); }
        // Something else than the password, such as a code.
        function onPromptChanged() { root.say(authenticator.prompt, false); root.question(); }
        function onNoninteractiveError(kind, who) { root.say(who.errorMessage, true); }
    }
    // Asks again when the one before has given up.
    Timer { interval: 1000; repeat: true; running: face.open && root.mine && !authenticator.unlocked; onTriggered: authenticator.startAuthenticating() }

    Locker.ActiveScreenMonitor {
        id: display
        lockscreenState: Locker.LockscreenState
        window: root.Window.window
        onActiveChanged: if (!active) face.open = false
    }

    MouseArea {
        property bool moved: false
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: face.open ? Qt.ArrowCursor : Qt.BlankCursor
        onPressed: { face.open = true; rest.restart(); }
        // The first one only says where the pointer is.
        onPositionChanged: { if (moved) { face.open = true; rest.restart(); } moved = true; }

        Face {
            id: face
            anchors.fill: parent
            focus: true
            pictures: [StandardPaths.writableLocation(StandardPaths.GenericDataLocation) + "/smooth/screens/wallpaper.png"]
            name: kscreenlocker_userName
            avatar: kscreenlocker_userImage !== "" ? "file://" + kscreenlocker_userImage.split("/").map(encodeURIComponent).join("/") : ""
            ask: !root.allowed
            caps: capsLock.locked
            onStir: rest.restart()
            onOpenChanged: {
                if (open) {
                    const before = PasswordSync.owner;
                    PasswordSync.owner = root;
                    if (before && before !== root) before.hand();
                    root.Window.window?.requestActivate();
                    if (!root.allowed) authenticator.startAuthenticating();
                    rest.restart();
                } else {
                    busy = false;
                    message = "";
                    if (!root.mine) return;
                    PasswordSync.owner = null;
                    PasswordSync.password = "";
                    PasswordSync.waiting = null;
                    PasswordSync.asked = false;
                    authenticator.stopAuthenticating();
                }
            }
            onDismiss: open = false
            onPasswordChanged: if (root.mine) { PasswordSync.password = password; rest.restart(); }
            onSubmit: {
                if (root.allowed) {
                    Qt.quit();
                } else {
                    busy = true;
                    message = "";
                    root.send(password);
                }
            }
            buttons: [
                Button { glyph: "\uE708"; label: Words.tr("Sleep"); shown: session.canSuspend; onAct: session.suspend() },
                Button { glyph: "\uE77B"; label: Words.tr("Switch user"); shown: session.canSwitchUser; onAct: session.switchUser() }
            ]
            extra: Text {
                width: parent.width
                visible: (authenticator.authenticatorTypes & Locker.Authenticator.Fingerprint) !== 0
                height: visible ? implicitHeight : 0
                text: Words.tr("Or use the fingerprint reader")
                color: Qt.rgba(1, 1, 1, 0.6)
                font.pixelSize: 12
                horizontalAlignment: Text.AlignHCenter
            }
        }
    }
    Connections {
        target: PasswordSync
        function onPasswordChanged() { if (face.password !== PasswordSync.password) face.password = PasswordSync.password; }
    }
    // Nobody there any more.
    Timer { id: rest; interval: 15000; onTriggered: if (face.password === "" && !face.busy) face.open = false; else restart() }
}
