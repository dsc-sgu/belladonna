import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: editor
    required property var desktop
    property int serial: 0
    property string pending: ""
    property bool manual: false
    property string validationError: ""
    property var preview: null
    anchors.centerIn: parent
    modal: true
    width: 490
    title: qsTr("Расписание напоминаний")

    function setVisual(rule) {
        const visual = /^(\d+) (\d+) (\*|\d+) \* (\*|[0-7](?:,[0-7])*)$/.exec(rule)
        if (!visual || (visual[3] !== "*" && visual[4] !== "*"))
            return false
        minute.value = Number(visual[1])
        hour.value = Number(visual[2])
        frequency.currentIndex = visual[3] !== "*" ? 2 : visual[4] !== "*" ? 1 : 0
        dayOfMonth.value = Number(visual[3]) || 1
        const weekdays = visual[4].split(",").map(value => Number(value) % 7)
        for (let i = 0; i < days.count; ++i)
            days.itemAt(i).checked = weekdays.includes((i + 1) % 7)
        return true
    }

    function openRule(rule) {
        manual = !setVisual(rule)
        expression.text = rule
        open()
        validate()
    }

    function rule() {
        if (manual)
            return expression.text
        const selected = []
        for (let i = 0; i < days.count; ++i)
            if (days.itemAt(i).checked)
                selected.push((i + 1) % 7)
        return minute.value + " " + hour.value + " " +
            (frequency.currentIndex === 2 ? dayOfMonth.value : "*") + " * " +
            (frequency.currentIndex === 1 ? selected.join(",") : "*")
    }

    function validate() {
        if (!visible)
            return
        preview = null
        pending = "schedule-preview-" + ++serial
        desktop.command(pending, "preview", {cron: rule()})
    }

    Connections {
        target: editor.desktop
        function onReply(request, data, error) {
            if (request !== editor.pending || !editor.visible)
                return
            editor.validationError = error
            if (request.startsWith("schedule-save-") && !error) {
                editor.close()
            } else {
                editor.preview = error ? null : data
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            visible: !editor.manual
            Label { text: qsTr("Повторять") }
            ComboBox {
                id: frequency
                model: [qsTr("Ежедневно"), qsTr("Еженедельно"), qsTr("Ежемесячно")]
                onActivated: editor.validate()
            }
        }
        RowLayout {
            visible: !editor.manual
            Label { text: qsTr("Время") }
            SpinBox { id: hour; from: 0; to: 23; editable: true; onValueModified: editor.validate() }
            Label { text: ":" }
            SpinBox { id: minute; from: 0; to: 59; editable: true; onValueModified: editor.validate() }
        }
        RowLayout {
            visible: !editor.manual && frequency.currentIndex === 1
            Repeater {
                id: days
                model: [qsTr("Пн"), qsTr("Вт"), qsTr("Ср"), qsTr("Чт"), qsTr("Пт"), qsTr("Сб"), qsTr("Вс")]
                CheckBox {
                    required property string modelData
                    text: modelData
                    onClicked: editor.validate()
                }
            }
        }
        RowLayout {
            visible: !editor.manual && frequency.currentIndex === 2
            Label { text: qsTr("Число месяца") }
            SpinBox { id: dayOfMonth; from: 1; to: 31; editable: true; onValueModified: editor.validate() }
        }
        TextField {
            objectName: "cronExpression"
            id: expression
            visible: editor.manual
            Layout.fillWidth: true
            placeholderText: qsTr("Минута, час, день месяца, месяц, день недели")
            onTextEdited: editor.validate()
        }
        Button {
            objectName: "editManualCron"
            text: editor.manual ? qsTr("Конструктор") : qsTr("Редактировать cron")
            onClicked: {
                if (editor.manual) {
                    if (!editor.preview || !editor.setVisual(expression.text)) {
                        editor.validationError = qsTr("Это выражение редактируется вручную.")
                        return
                    }
                    editor.manual = false
                } else {
                    expression.text = editor.rule()
                    editor.manual = true
                }
                editor.validate()
            }
        }
        Label { visible: editor.validationError !== ""; text: editor.validationError; wrapMode: Text.Wrap; Layout.fillWidth: true }
        Label {
            visible: editor.preview !== null
            text: editor.preview ? editor.preview.description + " · " + editor.preview.timezone + "\n" + editor.preview.next.join("\n") : ""
            Layout.fillWidth: true
        }
        RowLayout {
            Layout.alignment: Qt.AlignRight
            Button { text: qsTr("Отмена"); onClicked: editor.close() }
            Button {
                objectName: "saveSchedule"
            text: qsTr("Сохранить")
                enabled: editor.preview !== null
                onClicked: {
                    editor.pending = "schedule-save-" + ++editor.serial
                    editor.desktop.command(editor.pending, "save_schedule", {cron: editor.rule()})
                }
            }
        }
    }
}
