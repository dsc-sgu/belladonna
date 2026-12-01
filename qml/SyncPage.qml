import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: page
    required property var desktop
    readonly property var rows: desktop.snapshot.connections || []
    readonly property var selected: rows.filter(row => row.selected)
    readonly property var run: desktop.snapshot.run || {}
    readonly property var schedule: desktop.snapshot.schedule || {}

    function status(connection) {
        const row = (run.connections || []).find(item => item.connection_id === connection)
        if (!row)
            return ""
        if (row.error)
            return row.error.message
        const value = row.write_status || row.read_status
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
            model: page.rows
            ScrollBar.vertical: ScrollBar {}
            delegate: ItemDelegate {
                id: delegate
                required property var modelData
                width: ListView.view.width
                contentItem: RowLayout {
                    CheckBox {
                        checked: delegate.modelData.selected
                        enabled: !page.desktop.busy
                        Accessible.name: qsTr("Выбрать %1").arg(delegate.modelData.name)
                        onClicked: {
                            const ids = page.selected.map(row => row.connection_id)
                                .filter(id => id !== delegate.modelData.connection_id)
                            if (checked)
                                ids.push(delegate.modelData.connection_id)
                            page.desktop.select_connections(ids)
                        }
                    }
                    Label {
                        Layout.fillWidth: true
                        text: delegate.modelData.name
                        elide: Text.ElideRight
                    }
                    Label {
                        Layout.fillWidth: true
                        text: page.status(delegate.modelData.connection_id)
                        wrapMode: Text.Wrap
                    }
                    Button {
                        text: qsTr("Настроить")
                        enabled: !page.desktop.busy
                        onClicked: wizard.openFor(delegate.modelData)
                    }
                    Button {
                        text: qsTr("Удалить")
                        enabled: !page.desktop.busy
                        onClicked: {
                            confirmation.connection = delegate.modelData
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
                text: page.desktop.busy ? qsTr("Остановить") : qsTr("Синхронизировать выбранные")
                enabled: page.desktop.busy ? page.run.local === true : page.selected.length > 0
                onClicked: page.desktop.busy ? page.desktop.cancel_sync() : page.desktop.start_sync()
            }
        }
    }

    ConnectionDialog { id: wizard; desktop: page.desktop }
    ScheduleDialog { id: editor; desktop: page.desktop }

    Dialog {
        id: confirmation
        property var connection
        anchors.centerIn: parent
        modal: true
        title: qsTr("Удалить подключение?")
        standardButtons: Dialog.Yes | Dialog.No
        Label { text: confirmation.connection ? confirmation.connection.name : "" }
        onAccepted: page.desktop.command("", "remove", {id: connection.connection_id})
    }
}
