import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: page
    required property var desktop
    required property var connectionsModel
    signal bankResultRequested(string connection)
    readonly property var rows: desktop.snapshot.connections || []
    readonly property var selected: rows.filter(row => row.selected)
    readonly property var run: desktop.snapshot.run || {}
    readonly property var schedule: desktop.snapshot.schedule || {}

    function connectionResult(connection) {
        return (run.connections || []).find(item => item.connection_id === connection)
    }

    function status(row) {
        if (!row)
            return ""
        if (row.error)
            return row.error.message
        const value = row.read_status === "running" ? row.read_status : (row.write_status || row.read_status)
        switch (value) {
        case "running": return row.write_status === "running" ? qsTr("Запись") : qsTr("Чтение")
        case "pending": return qsTr("Ожидает")
        case "succeeded": return qsTr("Готово")
        case "skipped": return qsTr("Пропущено")
        case "partial": return qsTr("Частично")
        case "interrupted": return qsTr("Остановлено")
        case "failed": return qsTr("Ошибка")
        default: return ""
        }
    }

    ColumnLayout {
        anchors.fill: parent
        RowLayout {
            CheckBox {
                objectName: "selectAllConnections"
                tristate: true
                enabled: !page.desktop.busy && page.rows.length > 0
                Accessible.name: qsTr("Выбрать все подключения")
                checkState: page.selected.length === 0 ? Qt.Unchecked :
                    page.selected.length === page.rows.length ? Qt.Checked : Qt.PartiallyChecked
                nextCheckState: function () { return checkState === Qt.Checked ? Qt.Unchecked : Qt.Checked }
                onClicked: page.desktop.select_connections(checkState === Qt.Checked ?
                    page.rows.map(row => row.connection_id) : [])
            }
            Label { text: qsTr("Подключения"); font.bold: true; Layout.fillWidth: true }
            Button {
                text: qsTr("Добавить агрегатор…")
                enabled: !page.desktop.busy
                onClicked: wizard.openFor(null)
            }
        }

        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: page.connectionsModel
            ScrollBar.vertical: ScrollBar {}
            delegate: ItemDelegate {
                id: delegate
                required property string connection_id
                required property string name
                required property string provider_key
                required property bool selected
                readonly property var result: page.connectionResult(connection_id)
                readonly property var diagnostics: result?.error?.details?.fns_details || []
                readonly property bool bankReady: provider_key === "ofx" &&
                    ["succeeded", "partial"].includes(result?.read_status)
                readonly property bool anytypeDiagnostic: provider_key === "anytype"
                    && (page.rows.some(row => row.connection_id === connection_id && row.delivery_issue)
                        || ["delivery_unknown", "delivery_rejected"].includes(result?.error?.code))
                readonly property var connection: ({
                    connection_id: connection_id, name: name, provider_key: provider_key
                })
                width: ListView.view.width
                contentItem: RowLayout {
                    CheckBox {
                        checked: delegate.selected
                        enabled: !page.desktop.busy
                        Accessible.name: qsTr("Выбрать %1").arg(delegate.name)
                        onClicked: {
                            const ids = page.selected.map(row => row.connection_id)
                                .filter(id => id !== delegate.connection_id)
                            if (checked)
                                ids.push(delegate.connection_id)
                            page.desktop.select_connections(ids)
                        }
                    }
                    Label {
                        Layout.preferredWidth: 24
                        horizontalAlignment: Text.AlignHCenter
                        text: delegate.provider_key === "fns" ? "▤" :
                            delegate.provider_key === "anytype" ? "◈" : "◫"
                        Accessible.ignored: true
                    }
                    Label {
                        Layout.preferredWidth: Math.round(delegate.width * 0.25)
                        text: delegate.name
                        elide: Text.ElideRight
                    }
                    Label {
                        objectName: "syncStatus-" + delegate.connection_id
                        Layout.fillWidth: true
                        Layout.preferredWidth: 0
                        text: page.status(delegate.result)
                        wrapMode: Text.Wrap
                        horizontalAlignment: Text.AlignLeft
                    }
                    Item {
                        implicitWidth: detailsButton.implicitWidth
                        implicitHeight: detailsButton.implicitHeight
                        Button {
                            id: detailsButton
                            anchors.fill: parent
                            objectName: delegate.bankReady ? "bankDetails" : (delegate.anytypeDiagnostic ? "anytypeDetails" : "fnsDetails")
                            text: delegate.bankReady ? qsTr("Выписка…") : qsTr("Подробности…")
                            visible: delegate.bankReady || delegate.anytypeDiagnostic || delegate.diagnostics.length > 0
                            onClicked: {
                                if (delegate.bankReady)
                                    page.bankResultRequested(delegate.connection_id)
                                else if (delegate.anytypeDiagnostic)
                                    anytypeDetails.inspect(delegate.connection_id)
                                else
                                    detailDiagnostics.showReports(delegate.diagnostics)
                            }
                        }
                    }
                    Button {
                        text: qsTr("Настроить")
                        enabled: !page.desktop.busy
                        onClicked: wizard.openFor(delegate.connection)
                    }
                    Button {
                        text: qsTr("Удалить")
                        enabled: !page.desktop.busy
                        onClicked: {
                            confirmation.connection = delegate.connection
                            confirmation.open()
                        }
                    }
                }
            }
        }

        Frame {
            Layout.fillWidth: true
            RowLayout {
                anchors.fill: parent
                CheckBox {
                    text: qsTr("Напоминать")
                    checked: page.schedule.enabled || false
                    onClicked: page.desktop.command("", "toggle_schedule", checked)
                }
                Label {
                    text: page.schedule.cron === "0 18 * * 0" ? qsTr("По воскресеньям, 18:00") : (page.schedule.cron || "")
                    Layout.fillWidth: true
                }
                Button {
                    text: qsTr("Изменить…")
                    onClicked: editor.openRule(page.schedule.cron || "")
                }
            }
        }

        RowLayout {
            Label { text: page.desktop.notice; wrapMode: Text.Wrap; Layout.fillWidth: true }
            BusyIndicator { running: page.desktop.busy; visible: running }
            Button {
                objectName: "runSynchronization"
                text: page.desktop.busy ? qsTr("Остановить") : qsTr("Синхронизировать выбранные")
                enabled: page.desktop.busy ? page.run.local === true : page.selected.length > 0
                onClicked: page.desktop.busy ? page.desktop.cancel_sync() : page.desktop.start_sync()
            }
        }
    }

    ConnectionDialog { id: wizard; desktop: page.desktop }
    ScheduleDialog { id: editor; desktop: page.desktop }
    FnsDiagnosticsWindow { id: detailDiagnostics; objectName: "fnsDiagnostics" }
    AnytypeDeliveryWindow { id: anytypeDetails; desktop: page.desktop; objectName: "anytypeDiagnostics" }

    ModalDialog {
        id: confirmation
        property var connection
        width: Math.min(460, page.width - 32)
        title: qsTr("Удалить подключение?")
        standardButtons: Dialog.Yes | Dialog.No
        ColumnLayout {
            Label { text: confirmation.connection ? confirmation.connection.name : "" }
            Label { text: qsTr("Локальная история и опубликованные объекты сохранятся.") }
        }
        onAccepted: page.desktop.command("", "remove", {id: connection.connection_id})
    }
}
