/*
 * Copyright 2025 Google LLC
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 *
 * you may not use this file except in compliance with the License.
 *
 * You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 *
 * distributed under the License is distributed on an "AS IS" BASIS,
 *
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 *
 * See the License for the specific language governing permissions and
 *
 * limitations under the License.
 *
 *
 */

package com.google.android.gms.nearby.storage

/** Android implementation of [PlatformDatabaseStorage]. */
import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import androidx.core.database.sqlite.transaction

/** Android implementation of [PlatformDatabaseStorage]. */
class AndroidDatabaseStorage(context: Context) : PlatformDatabaseStorage {
  private val dbHelper = DatabaseHelper(context)

  override fun get(key: String): ByteArray? {
    val db = dbHelper.readableDatabase
    db
      .query(
        /* table = */ TABLE_NAME,
        /* columns = */ arrayOf(COLUMN_VALUE),
        /* selection = */ "$COLUMN_KEY = ?",
        /* selectionArgs = */ arrayOf(key),
        /* groupBy = */ null,
        /* having = */ null,
        /* orderBy = */ null,
      )
      .use { cursor ->
        if (cursor.moveToFirst()) {
          return cursor.getBlob(cursor.getColumnIndexOrThrow(COLUMN_VALUE))
        }
      }
    return null
  }

  override fun getByPrefix(keyPrefix: String): List<DatabaseEntry> {
    val db = dbHelper.readableDatabase
    val entries = mutableListOf<DatabaseEntry>()
    db
      .query(
        /* table = */ TABLE_NAME,
        /* columns = */ arrayOf(COLUMN_KEY, COLUMN_VALUE),
        /* selection = */ "$COLUMN_KEY LIKE ?",
        /* selectionArgs = */ arrayOf("$keyPrefix%"),
        /* groupBy = */ null,
        /* having = */ null,
        /* orderBy = */ null,
      )
      .use { cursor ->
        val keyIndex = cursor.getColumnIndexOrThrow(COLUMN_KEY)
        val valueIndex = cursor.getColumnIndexOrThrow(COLUMN_VALUE)
        while (cursor.moveToNext()) {
          val key = cursor.getString(keyIndex)
          val value = cursor.getBlob(valueIndex)
          entries.add(DatabaseEntry(key, value))
        }
      }
    return entries
  }

  override fun insert(key: String, value: ByteArray) {
    val db = dbHelper.writableDatabase
    val values =
      ContentValues().apply {
        put(COLUMN_KEY, key)
        put(COLUMN_VALUE, value)
      }
    db.insertWithOnConflict(TABLE_NAME, null, values, SQLiteDatabase.CONFLICT_REPLACE)
  }

  override fun remove(key: String): ByteArray? {
    val db = dbHelper.writableDatabase
    var value: ByteArray? = null
    db.transaction {
      this.query(
          /* table = */ TABLE_NAME,
          /* columns = */ arrayOf(COLUMN_VALUE),
          /* selection = */ "$COLUMN_KEY = ?",
          /* selectionArgs = */ arrayOf(key),
          /* groupBy = */ null,
          /* having = */ null,
          /* orderBy = */ null,
        )
        .use { cursor ->
          if (cursor.moveToFirst()) {
            value = cursor.getBlob(cursor.getColumnIndexOrThrow(COLUMN_VALUE))
            delete(TABLE_NAME, "$COLUMN_KEY = ?", arrayOf(key))
          }
        }
    }
    return value
  }

  private class DatabaseHelper(context: Context) :
    SQLiteOpenHelper(context, DATABASE_NAME, null, DATABASE_VERSION) {
    override fun onCreate(db: SQLiteDatabase) {
      db.execSQL("CREATE TABLE $TABLE_NAME ($COLUMN_KEY TEXT PRIMARY KEY, $COLUMN_VALUE BLOB)")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
      db.execSQL("DROP TABLE IF EXISTS $TABLE_NAME")
      onCreate(db)
    }
  }

  companion object {
    private const val DATABASE_NAME = "beto_core_storage.db"
    private const val DATABASE_VERSION = 1
    private const val TABLE_NAME = "storage"
    private const val COLUMN_KEY = "key"
    private const val COLUMN_VALUE = "value"
  }
}
