// There is one screen of ours for each display, but only one that checks the password.
pragma Singleton
import QtQuick

QtObject {
    property string password
    /// The one with the open pill. Another that closes must not end what this one has begun.
    property var owner: null
    /// Whether the system waits for an answer. One that comes too early would be lost, and after a wrong password it
    /// takes a few seconds until it asks again.
    property bool asked: false
    /// What to answer as soon as it does.
    property var waiting: null
}
