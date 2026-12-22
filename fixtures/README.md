# Example syllabi

Both examples come from openly licensed course documents. The licence of each source applies to the files made from it: Creative Commons Attribution 4.0 (CC BY 4.0), https://creativecommons.org/licenses/by/4.0/

## open-source-course.txt

- Source: "Open source" course syllabus, Pierre Poulain, 2023. https://doi.org/10.5281/zenodo.8403366
- Licence: CC BY 4.0
- Changes: the PDF was turned into text with Poppler's `pdftotext -layout`, and the teacher's email address was removed.

## anthropology.txt and anthropology.xpdf.txt

- Source: Anthropology An Introduction Syllabus (2022-2023), Jess Beck, 2023. https://doi.org/10.5281/zenodo.10037777
- Licence: CC BY 4.0
- Changes: this is an adaptation, not the original document. Its topics and readings were shortened and put into a session table with 13 rows. The session numbers, the repeated sessions, the "(Important)" mark and the lecturer placeholders were added to test the parser. The table was typeset with LaTeX and the same PDF was turned into text twice: with Poppler's `pdftotext -layout` (`anthropology.txt`) and with Xpdf's `pdftotext -table` (`anthropology.xpdf.txt`), the options the program uses.
