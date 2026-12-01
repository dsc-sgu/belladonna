import QtQuick
import QtTest
import Qt.labs.qmlmodels
import "../../qml" as Belladona

Item {
    width: 900
    height: 600

    QtObject {
        id: backend
        signal reply(string request, var data, string error)
        function command(request, action, argument) {}
    }

    TableModel {
        id: expenses
        TableModelColumn { display: "date" }
        TableModelColumn { display: "title" }
        TableModelColumn { display: "category" }
        TableModelColumn { display: "amount" }
        rows: [
            {date: "2026-11-28", title: "Хлеб", category: "Продукты", amount: "50,01 ₽"},
            {date: "2026-11-29", title: "Сыр", category: "Продукты", amount: "199,99 ₽"}
        ]
    }

    Belladona.ExpensesPage {
        id: page
        anchors.fill: parent
        desktop: backend
        expensesModel: expenses
        report: ({total_cents: 25000, expenses: [
            {id: "bread", title: "Хлеб", expense_date: "2026-11-28", amount_cents: 5001, receipt_id: "receipt"},
            {id: "cheese", title: "Сыр", expense_date: "2026-11-29", amount_cents: 19999, receipt_id: "receipt"}
        ]})
    }

    TestCase {
        name: "Таблица расходов"
        when: windowShown

        function test_expenseCellsOpenTheirRow() {
            const table = findChild(page, "expensesTable")
            const cell = Qt.point(1, 1)
            tryVerify(() => table.itemAtCell(cell)?.contentItem?.text === "Сыр")
            compare(table.itemAtCell(Qt.point(3, 0)).contentItem.text, "50,01 ₽")
            mouseClick(table.itemAtCell(cell))
            tryVerify(() => page.current && page.current.id === "cheese")
        }
    }
}
