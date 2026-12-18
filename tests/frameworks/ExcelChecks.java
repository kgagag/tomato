package tomato.test;

import java.io.*;
import cn.hutool.poi.excel.*;
import org.apache.poi.hssf.usermodel.HSSFWorkbook;
import org.apache.poi.xssf.usermodel.XSSFWorkbook;
import org.apache.poi.ss.usermodel.*;
import org.apache.poi.ss.util.CellReference;

public class ExcelChecks {
    static final String TEXT = "番茄";
    static final File XLS = new File("book.xls");
    static final File XLSX = new File("book.xlsx");

    static void check(String text, double number) {
        if (!TEXT.equals(text) || number != 42.5) throw new AssertionError("cells");
        System.out.println(text + "/" + number);
    }

    static void write(Workbook book, File file) throws Exception {
        try (Workbook wb = book; OutputStream out = new FileOutputStream(file)) {
            Row row = wb.createSheet("data").createRow(0);
            row.createCell(0).setCellValue(TEXT);
            row.createCell(1).setCellValue(42.5);
            wb.write(out);
        }
    }

    static void read(Workbook book) {
        Row row = book.getSheet("data").getRow(0);
        check(row.getCell(0).getStringCellValue(), row.getCell(1).getNumericCellValue());
    }

    // 在 OpenJDK 上独立打开另一个进程写出的工作簿，不依赖写入端的读取逻辑。
    public static class Verify {
        public static void main(String[] args) throws Exception {
            boolean xlsx = XLSX.isFile();
            try (InputStream in = new FileInputStream(xlsx ? XLSX : XLS);
                 Workbook book = xlsx ? new XSSFWorkbook(in) : new HSSFWorkbook(in)) {
                if (!args[0].equals(book.getSheetName(0))) throw new AssertionError("sheet name");
                Row row = book.getSheetAt(0).getRow(0);
                check(row.getCell(0).getStringCellValue(), row.getCell(1).getNumericCellValue());
            }
        }
    }

    public static class PoiXls {
        public static void main(String[] args) throws Exception {
            write(new HSSFWorkbook(), XLS);
            try (InputStream in = new FileInputStream(XLS); Workbook book = new HSSFWorkbook(in)) {
                read(book);
            }
        }
    }

    public static class PoiXlsx {
        public static void main(String[] args) throws Exception {
            write(new XSSFWorkbook(), XLSX);
            try (InputStream in = new FileInputStream(XLSX); Workbook book = new XSSFWorkbook(in)) {
                read(book);
            }
        }
    }

    public static class PoiAddress {
        public static void main(String[] args) {
            CellReference cell = new CellReference("AA42");
            System.out.println(cell.getRow() + "/" + cell.getCol() + "/" + cell.formatAsString());
        }
    }

    public static class JExcel {
        public static void main(String[] args) throws Exception {
            jxl.write.WritableWorkbook book = jxl.Workbook.createWorkbook(XLS);
            jxl.write.WritableSheet sheet = book.createSheet("data", 0);
            sheet.addCell(new jxl.write.Label(0, 0, TEXT));
            sheet.addCell(new jxl.write.Number(1, 0, 42.5));
            book.write();
            book.close();
            jxl.Workbook copy = jxl.Workbook.getWorkbook(XLS);
            jxl.Sheet data = copy.getSheet("data");
            check(data.getCell(0, 0).getContents(), ((jxl.NumberCell) data.getCell(1, 0)).getValue());
            copy.close();
        }
    }

    public static class HutoolExcel {
        public static void main(String[] args) {
            try (ExcelWriter writer = ExcelUtil.getWriter(XLSX)) {
                writer.writeCellValue(0, 0, TEXT);
                writer.writeCellValue(1, 0, 42.5);
            }
            try (ExcelReader reader = ExcelUtil.getReader(XLSX)) {
                check((String)reader.readCellValue(0, 0), ((Number)reader.readCellValue(1, 0)).doubleValue());
            }
        }
    }
}
